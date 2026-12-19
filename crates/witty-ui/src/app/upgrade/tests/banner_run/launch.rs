//! Reconnects that ask for the current default profile. Capture the actual background connect request
//! and follow a refusal from the reconnect through Welcome and expiry.

use super::*;
use crate::conn::ServerStart;
use witty_protocol::{LaunchCwd, LaunchSpec};

#[derive(Clone, Copy, Debug)]
enum DefaultProfile {
    Configured,
    Absent,
    Refused,
}

use DefaultProfile::{Absent, Configured, Refused};

const CASES: [DefaultProfile; 3] = [Configured, Absent, Refused];

fn check(
    mut app: ClientApp,
    profile: DefaultProfile,
    attach: AttachTo,
    start: ServerStart,
    reconnect: impl FnOnce(&mut ClientApp),
) {
    let (launch, notice) = match profile {
        Configured => {
            let mut project = witty_config::Profile::default();
            project.name = "Project".into();
            project.command = Some(vec!["build".into()]);
            project.cwd = witty_config::ProfileCwd::Fixed("~/src".into());
            let s = app.settings.get_mut();
            s.default_profile = Some(project.name.clone());
            s.profiles.push(project);
            s.shell_integration.enabled = true;
            app.profiles.home = Some("/home/user".into());
            let spec = LaunchSpec {
                profile: WireName::cut("Project"),
                command: [WireText::cut("build")].into(),
                cwd: LaunchCwd::Path(WirePath::new("/home/user/src").unwrap()),
                shell_integration: true,
                ..LaunchSpec::default()
            };
            (Some(spec), None)
        }
        Absent => {
            app.settings.get_mut().profiles.clear();
            (None, None)
        }
        Refused => {
            crate::app::tests::refused_default(&mut app);
            let error = app
                .profiles
                .default_launch(app.settings.get())
                .expect_err("over the path cap");
            (None, Some(crate::app::not_launched(&error)))
        }
    };
    let (tx, rx) = unbounded();
    app.connect = Arc::new(move |req: ConnectRequest| {
        let mut conn = Connection::pair_for_test();
        conn.set_attach(req.attach.clone());
        tx.send((req.attach, req.start, req.launch)).unwrap();
        Ok(conn)
    });
    assert!(app.notice.is_none());
    let before = Instant::now();
    reconnect(&mut app);
    let issued = app.notice.clone();
    assert_eq!(
        issued.as_ref().map(|(text, _)| text),
        notice.as_ref(),
        "{profile:?}"
    );
    if let Some((_, expires)) = &issued {
        assert!(!app.notice_is_opening);
        let lifetime = Duration::from_secs(6);
        assert!((before + lifetime..=Instant::now() + lifetime).contains(expires));
    }
    app.await_connect();
    app.drain();
    assert_eq!(app.conn_state(), Some(ConnState::Ready));
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [(attach, start, launch)],
        "{profile:?}"
    );
    assert_eq!(app.notice, issued, "Welcome must not refresh the notice");
    if let Some((_, expires)) = &mut app.notice {
        *expires = Instant::now();
        app.pass_in(AREA, 1.0, vec![], |a, ui| {
            assert!(a.draw_notice(ui).is_none());
        });
        app.drain();
        assert!(app.notice.is_none(), "no repeat after expiry");
    }
}

#[test]
fn manual_reconnect_uses_the_default() {
    for profile in CASES {
        check(
            ClientApp::for_test_offline(),
            profile,
            AttachTo::Default,
            ServerStart::IfNoneAnswers,
            ClientApp::restart,
        );
    }
}

#[test]
fn restart_now_without_a_saved_request_uses_the_default() {
    for profile in CASES {
        let mut app = ClientApp::for_test_offline();
        app.server = Server::Live(Connection::pair().0.with_stoppable_server_for_test());
        check(
            app,
            profile,
            AttachTo::Default,
            ServerStart::IfNoneAnswers,
            ClientApp::restart_server,
        );
    }
}

#[test]
fn a_cut_before_welcome_retries_the_attach_with_the_current_default() {
    for profile in CASES {
        let attach = AttachTo::NewWorkspace {
            cwd_from: None,
            name: None,
        };
        let (mut conn, peer) = Connection::pair();
        conn.set_attach(attach.clone());
        let mut app = ClientApp::for_test_offline();
        app.server = Server::Live(conn);
        check(app, profile, attach, ServerStart::IfSocketGone, |app| {
            peer.end(ConnState::ServerGone);
            app.drain();
        });
    }
}

fn after_upgrade(profile: DefaultProfile, result: TakeOver) {
    let busy = matches!(result, TakeOver::Busy(_));
    let fake = FakeUpgrade::with_servers(&[ServerSeen {
        pid: OLD_PID,
        takeover_proto: 1,
    }])
    .will(result);
    let (app, gate) = upgrading_from(&fake);
    check(app, profile, AttachTo::Default, ServerStart::Never, |app| {
        drop(gate);
        app.await_upgrade();
        if busy {
            assert!(app.notice.is_none(), "no reconnect until Try Again");
            app.try_upgrade_again();
        }
    });
}

#[test]
fn upgrade_without_a_saved_request_uses_the_default() {
    for profile in CASES {
        after_upgrade(profile, TakeOver::Done("done".into()));
    }
}

#[test]
fn failed_upgrade_reconnects_with_the_default() {
    for profile in CASES {
        after_upgrade(profile, TakeOver::Failed("aborted".into()));
    }
}

#[test]
fn try_again_after_a_busy_upgrade_uses_the_default() {
    for profile in CASES {
        after_upgrade(profile, TakeOver::Busy("busy".into()));
    }
}
