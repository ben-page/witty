//! Whether a window should announce a refused launch on a retry before `Welcome`.

use super::*;
use crate::app::tests::refused_default;

/// Connect without `Welcome`, preserving the attach that a cut will retry.
fn record(app: &mut ClientApp) -> Receiver<(AttachTo, ServerStart, Option<LaunchSpec>)> {
    let (tx, rx) = crossbeam_channel::unbounded();
    app.connect = Arc::new(move |req| {
        let mut conn = Connection::pair().0;
        conn.set_attach(req.attach.clone());
        tx.send((req.attach, req.start, req.launch)).unwrap();
        Ok(conn)
    });
    rx
}

fn cut(app: &mut ClientApp) {
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.await_connect();
    assert_eq!(app.conn_state(), Some(ConnState::Connecting));
}

fn warning(app: &ClientApp) -> String {
    let error = app
        .profiles
        .default_launch(app.settings.get())
        .expect_err("refused");
    crate::app::not_launched(&error)
}

#[test]
fn a_cut_warns_only_if_the_attach_can_use_the_refused_launch() {
    use witty_protocol::{HandoffRequest, WorkspaceId};
    let id = WorkspaceId::from(42);
    let cases = [
        (AttachTo::Default, true),
        (
            AttachTo::NewWorkspace {
                cwd_from: None,
                name: None,
            },
            true,
        ),
        (AttachTo::Overview, false),
        (AttachTo::Workspace(id), false),
        (AttachTo::Tray { launch_token: None }, false),
        (
            AttachTo::Handoff {
                request: HandoffRequest::Workspace(id),
                activation_token: None,
            },
            false,
        ),
        (
            AttachTo::Handoff {
                request: HandoffRequest::Raise,
                activation_token: None,
            },
            true,
        ),
        (
            AttachTo::Handoff {
                request: HandoffRequest::NewWorkspace { cwd_from: None },
                activation_token: None,
            },
            true,
        ),
    ];
    for (attach, should_warn) in cases {
        let mut app = ClientApp::for_test_offline();
        refused_default(&mut app);
        assert!(app.notice.is_none());
        let mut conn = Connection::pair().0;
        conn.set_attach(attach.clone());
        app.server = Server::Live(conn);
        let rx = record(&mut app);
        cut(&mut app);
        let sent: Vec<_> = rx.try_iter().collect();
        assert_eq!(sent, [(attach.clone(), ServerStart::IfSocketGone, None)]);
        let expected = should_warn.then(|| warning(&app));
        assert_eq!(app.notice.map(|n| n.0), expected, "{attach:?}");
    }
}

#[test]
fn an_overview_cut_still_sends_a_valid_default_launch() {
    let mut app = ClientApp::for_test_offline();
    let default = app
        .profiles
        .default_launch(app.settings.get())
        .unwrap()
        .unwrap();
    let rx = record(&mut app);
    app.reconnect_to(&AttachTo::Overview, ServerStart::Never);
    app.await_connect();
    cut(&mut app);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            (
                AttachTo::Overview,
                ServerStart::Never,
                Some(default.clone())
            ),
            (AttachTo::Overview, ServerStart::IfSocketGone, Some(default)),
        ]
    );
    assert!(app.notice.is_none());
}

#[test]
fn a_cut_does_not_repeat_an_expired_refusal() {
    use crate::app::test_support::AREA;
    let mut app = ClientApp::for_test_offline();
    refused_default(&mut app);
    let rx = record(&mut app);
    app.restart();
    app.await_connect();
    assert!(app.notice.as_ref().unwrap().0.starts_with("Not launched:"));
    app.notice.as_mut().unwrap().1 = Instant::now();
    app.pass_in(AREA, 1.0, vec![], |a, ui| {
        assert!(a.draw_notice(ui).is_none());
    });
    assert!(app.notice.is_none());
    cut(&mut app);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            (AttachTo::Default, ServerStart::IfNoneAnswers, None),
            (AttachTo::Default, ServerStart::IfSocketGone, None),
        ]
    );
    assert!(app.notice.is_none());
}

#[test]
fn a_cut_preserves_a_replacement_notice_but_a_fresh_attempt_warns_again() {
    let mut app = ClientApp::for_test_offline();
    refused_default(&mut app);
    let rx = record(&mut app);
    app.restart();
    app.await_connect();
    let text = warning(&app);
    assert_eq!(app.notice.take().unwrap().0, text);
    app.show_notice("A different notice");
    let replacement = app.notice.clone();
    cut(&mut app);
    assert_eq!(app.notice, replacement);

    // A second cut leaves a banner. The user's next attempt is fresh, even before any Welcome.
    app.peer().end(ConnState::ServerGone);
    app.drain();
    app.restart();
    app.await_connect();
    assert_eq!(rx.try_iter().count(), 3);
    assert_eq!(app.notice.take().unwrap().0, text);
    assert!(app.pending_refusal.is_some());
    app.peer().ready(P);
    app.drain();
    assert!(app.pending_refusal.is_none());
}

#[test]
fn a_cut_announces_a_changed_cap_error_on_the_same_profile() {
    let mut app = ClientApp::for_test_offline();
    refused_default(&mut app);
    let _rx = record(&mut app);
    app.restart();
    app.await_connect();
    let first = app.notice.take().unwrap().0;
    app.profiles.home.as_mut().unwrap().push('x');
    let changed = warning(&app);
    assert_ne!(changed, first);
    cut(&mut app);
    assert_eq!(app.notice.unwrap().0, changed);
}

fn refused_request(app: &mut ClientApp) -> LaunchRequest {
    refused_default(app);
    let mut named = witty_config::Profile::default();
    named.name = "Named".into();
    named.cwd = witty_config::ProfileCwd::Fixed("~/x".into());
    named.command = Some(vec!["never-replay".into()]);
    app.settings.get_mut().profiles.push(named);
    let first = app
        .profiles
        .resolved_launch(app.settings.get(), Some("Named"));
    let attach = AttachTo::NewWorkspace {
        cwd_from: None,
        name: None,
    };
    let request = crate::app::new::launch_request(&attach, first, None);
    assert!(request.launch.is_none());
    assert_eq!(
        crate::app::not_launched(&request.refusal.as_ref().unwrap().error),
        warning(app)
    );
    request
}

#[test]
fn a_saved_refusal_matches_only_the_resolved_profile_even_after_a_failed_stop() {
    for same_profile in [true, false] {
        let mut app = ClientApp::for_test_offline();
        let request = refused_request(&mut app);
        let attach = request.attach.clone();
        app.launch_request = Some(request);
        app.server = Server::Live(Connection::pair().0);
        let rx = record(&mut app);
        app.restart_server();
        app.await_connect();
        assert!(matches!(app.server, Server::Failed(_)), "the stop failed");
        if same_profile {
            app.settings.get_mut().default_profile = Some("Named".into());
        }
        // Run the saved request, then retry it automatically with today's default.
        app.restart();
        app.await_connect();
        assert!(app.notice.is_none());
        cut(&mut app);
        let expected = (!same_profile).then(|| warning(&app));
        assert_eq!(app.notice.map(|n| n.0), expected);
        assert_eq!(
            rx.try_iter().collect::<Vec<_>>(),
            [
                (attach.clone(), ServerStart::IfNoneAnswers, None),
                (attach, ServerStart::IfSocketGone, None),
            ]
        );
    }
}

#[test]
fn a_saved_refusal_does_not_replay_its_command_when_the_folder_becomes_valid() {
    let mut app = ClientApp::for_test_offline();
    let request = refused_request(&mut app);
    let attach = request.attach.clone();
    app.launch_request = Some(request);
    app.profiles.home = Some("/home/user".into());
    let default = app
        .profiles
        .default_launch(app.settings.get())
        .unwrap()
        .unwrap();
    assert_ne!(default.profile, "Named");
    let rx = record(&mut app);
    app.reconnect_as_launched(ServerStart::Never);
    app.await_connect();
    cut(&mut app);
    assert_eq!(
        rx.try_iter().collect::<Vec<_>>(),
        [
            (attach.clone(), ServerStart::Never, None),
            (attach, ServerStart::IfSocketGone, Some(default)),
        ]
    );
    assert!(app.notice.is_none());
    assert!(app.pending_refusal.is_none());
}
