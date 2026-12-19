//! The window's connection lifecycle: what a failure says, a connection cut before `Welcome`, and the exit's wait
//! for the last messages. `refusal` checks launch warnings across attempts.

mod refusal;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use witty_protocol::{AttachTo, ClientMsg, PROTO_VERSION};

use super::super::test_support::{connects_to, frame_instant};
use super::*;
use crate::banner::BannerAction;
use crate::conn::{ConnState, Connection, StopError};

const P: u32 = PROTO_VERSION;

#[test]
fn a_stop_failure_is_not_called_unreachable() {
    let text = failure_text(&UiError::StopServer(StopError::StillRunning));
    assert_eq!(
        text,
        "Could not stop the old Witty server: the server is still running after SIGKILL."
    );
    let text = failure_text(&UiError::UntrustedPeer);
    assert_eq!(
        text,
        "Could not reach the Witty server: the server socket belongs to another user."
    );
}

#[test]
fn a_start_failure_says_so_once() {
    let text = failure_text(&UiError::StartServer(std::io::Error::other(
        "another server uses the state folder (/s/witty)",
    )));
    assert_eq!(
        text,
        "Could not start the Witty server: another server uses the state folder (/s/witty)."
    );
}

#[test]
fn a_connect_failure_says_so_once() {
    let text = failure_text(&UiError::Connect(
        witty_platform::PlatformError::NoRuntimeDir,
    ));
    assert_eq!(
        text,
        "Could not reach the Witty server: XDG_RUNTIME_DIR is not set; refusing to fall back to a shared directory."
    );
}

// A connection cut before `Welcome`.

/// A window whose connect answers each request with a connection the server cut with [`ConnState::ServerGone`],
/// after a `Welcome` when `welcomed`; the requests are recorded as [`connects_to`] does.
fn cut_connects(
    app: &mut ClientApp,
    welcomed: bool,
) -> Arc<Mutex<Vec<(AttachTo, crate::conn::ServerStart)>>> {
    connects_to(app, move || {
        let (conn, peer) = Connection::pair();
        if welcomed {
            peer.ready(P);
        }
        peer.end(ConnState::ServerGone);
        conn
    })
}

/// Cuts `app`'s connection before `Welcome` twice (restart, then the retry), and returns what each connect asked.
fn cut_twice(app: &mut ClientApp) -> Vec<(AttachTo, crate::conn::ServerStart)> {
    let asked = cut_connects(app, false);
    app.restart();
    app.await_connect();
    app.drain();
    app.await_connect();
    app.drain();
    // The second cut shows the banner and asks for nothing more.
    assert_eq!(
        app.current_banner(),
        Some((
            "The Witty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 2);
    asked
}

#[test]
fn a_connection_that_ends_before_welcome_is_tried_again_starting_a_server_only_once_the_socket_is_gone()
 {
    use crate::conn::ServerStart::{IfNoneAnswers, IfSocketGone};
    let mut app = ClientApp::for_test_offline();
    assert_eq!(
        cut_twice(&mut app),
        [
            (AttachTo::Default, IfNoneAnswers),
            (AttachTo::Default, IfSocketGone)
        ]
    );
}

/// While an upgrade holds starts, nothing may start a server, the retry included.
#[test]
fn a_cut_while_the_upgrade_holds_starts_is_retried_with_never() {
    use crate::conn::ServerStart::Never;
    let mut app = ClientApp::for_test_offline();
    app.upgrade.hold_server_start(Instant::now());
    assert_eq!(
        cut_twice(&mut app),
        [(AttachTo::Default, Never), (AttachTo::Default, Never)]
    );
}

#[test]
fn a_connection_that_ends_after_welcome_is_not_tried_again() {
    let mut app = ClientApp::for_test_offline();
    let asked = cut_connects(&mut app, true);
    app.restart();
    app.await_connect();
    app.drain();
    assert_eq!(asked.lock().unwrap().len(), 1);
    assert_eq!(
        app.current_banner(),
        Some((
            "The Witty server stopped.".to_owned(),
            BannerAction::Reconnect
        ))
    );
}

// A launch's handoff that came after its wait.

/// The server answers a launch's handoff after the launch gave up waiting and showed its window: the window closes
/// with nothing to detach from.
#[test]
fn a_late_handed_off_closes_the_window() {
    let mut app = ClientApp::for_test();
    let peer = app.peer();
    peer.sent();
    peer.end(ConnState::HandedOff);
    let out = app.run_frame(egui::RawInput::default(), frame_instant(0.0), |_| {});
    let commands = &out.viewport_output[&egui::ViewportId::ROOT].commands;
    assert!(
        commands.contains(&egui::ViewportCommand::Close),
        "{commands:?}"
    );
    assert!(app.life.detached(), "the window still owes a Detach");
    // The close that follows sends nothing to a server that has no window to detach.
    app.exit_within(LIVENESS, Duration::ZERO);
    let sent = peer.sent();
    assert!(!sent.contains(&ClientMsg::Detach), "{sent:?}");
}

// The exit's wait for the last messages (#127).

/// The upper bound of a wait that should end well before it.
const LIVENESS: Duration = Duration::from_secs(10);

#[test]
fn an_exit_waits_up_to_its_bound_for_the_last_messages() {
    let mut app = ClientApp::for_test();
    let (conn, open_gate) = Connection::stuck_writer_for_test();
    app.server = Server::Live(conn);
    let start = Instant::now();
    app.exit_within(Duration::from_millis(200), Duration::ZERO);
    let took = start.elapsed();
    open_gate();
    assert!(
        took >= Duration::from_millis(200),
        "the exit waited for the writer: {took:?}"
    );
    assert!(took < LIVENESS, "the wait is bounded: {took:?}");
}

/// A pair has no writer: the exit does not wait on it.
#[test]
fn an_exit_over_a_pair_does_not_wait() {
    let mut app = ClientApp::for_test();
    let start = Instant::now();
    app.exit_within(LIVENESS, Duration::ZERO);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
    assert!(app.take_sent().contains(&ClientMsg::Detach));
}
