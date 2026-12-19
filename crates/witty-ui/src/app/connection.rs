//! The connection's lifecycle as the window sees it: [`Server`], connecting on a background thread, restarting the
//! server and picking the connection up when it is made. [`ClientApp::poll_server`] and the writes to
//! `ClientApp::server` are here; `session` applies what the live connection delivers.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use witty_protocol::{AttachTo, ClientEnv, LaunchSpec, OverviewRequest};

use super::ClientApp;
use crate::conn::{
    ConnState, Connect, ConnectRequest, Connection, STOP_GRACE, ServerStart, UiError,
};
use crate::latency::FrameStamps;
use crate::overview::overlay::OverviewState;

/// How long a closing window waits for its writer to write what it queued last (its `Detach`, a `Reveal`) before
/// the process exits ([`Connection::flush`], #127). A local socket's write takes microseconds; the bound only keeps a
/// stalled server from holding the exit.
pub(super) const WRITE_EXIT_WAIT: Duration = Duration::from_millis(500);

/// The connection's lifecycle as the app sees it.
pub(super) enum Server {
    /// A background thread is connecting (and starting the server if needed).
    Connecting(Receiver<Result<Connection, UiError>>),
    /// Connected (the handshake may still be in progress).
    Live(Connection),
    /// The connection ended, and the window has taken its end
    /// ([`crate::conn::Incoming::End`]) after every message before it. The
    /// connection is kept: an incompatible server is stopped through it.
    Ended(Connection, ConnState),
    /// Connecting failed.
    Failed(String),
}

impl Server {
    /// The connection, live or ended.
    pub(super) fn conn(&self) -> Option<&Connection> {
        match self {
            Self::Live(c) | Self::Ended(c, _) => Some(c),
            Self::Connecting(_) | Self::Failed(_) => None,
        }
    }

    /// The connection's state as the window has taken it; `None` while
    /// connecting or after a failure. An end counts once the window drained
    /// it, after the messages that came first; until then the state stays
    /// where it was before the end.
    pub(super) fn state(&self) -> Option<ConnState> {
        match self {
            Self::Live(c) => Some(match c.state() {
                s @ (ConnState::Connecting | ConnState::Ready) => s,
                ConnState::Incompatible { .. }
                | ConnState::ServerGone
                | ConnState::Closed
                | ConnState::HandedOff => {
                    if c.proto().is_some() {
                        ConnState::Ready
                    } else {
                        ConnState::Connecting
                    }
                }
            }),
            Self::Ended(_, end) => Some(end.clone()),
            Self::Connecting(_) | Self::Failed(_) => None,
        }
    }
}

/// What a window was launched to attach: re-run once by the window that ran Upgrade… or Restart Now…, so the
/// window opens what it was started for after the new server is up.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct LaunchRequest {
    /// What the window attached.
    pub(crate) attach: AttachTo,
    /// The launch it sent with the attach.
    pub(crate) launch: Option<LaunchSpec>,
    /// If the launch was refused and the window warned, remember which refusal went with this request.
    pub(super) refusal: Option<Arc<super::bindings::LaunchRefusal>>,
    /// The Overview request it opened once connected (`witty --overview`).
    pub(crate) overview: Option<OverviewRequest>,
}

impl ClientApp {
    /// Picks up a finished background connect.
    pub(super) fn poll_server(&mut self) {
        let Server::Connecting(rx) = &self.server else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(conn)) => {
                self.forget_reported_focus();
                self.request_in_flight = None;
                self.empty.connected(conn.attach());
                self.server = Server::Live(conn);
                // An overlay opened while connecting: what it sent was
                // dropped.
                let again = self
                    .overview
                    .as_ref()
                    .map_or_else(Vec::new, OverviewState::resubscribe);
                for m in again {
                    self.send(m);
                }
                // `witty --overview`: queued after the attach.
                if let Some(request) = self.pending_overview.take() {
                    self.open_overview(request);
                }
            }
            Ok(Err(e)) => {
                tracing::warn!(error = %e, "could not connect");
                self.request_failed();
                self.server = Server::Failed(failure_text(&e));
            }
            Err(crossbeam_channel::TryRecvError::Empty) => {}
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                self.request_failed();
                self.server = Server::Failed(
                    "Could not reach the Witty server: the connect thread ended.".into(),
                );
            }
        }
    }

    /// Resolve today's default even on a retry before `Welcome`. Only that automatic retry can repeat a
    /// refusal from this same attempt. The original notice may have expired or been replaced meanwhile.
    fn reconnect_launch(&mut self, attach: &AttachTo, retry: bool) -> Option<LaunchSpec> {
        let first = self.profiles.resolved_launch(self.settings.get(), None);
        let request = super::new::launch_request(attach, first, None);
        if let Some(refusal) = &request.refusal
            && (!retry || self.pending_refusal.as_ref() != Some(refusal))
        {
            self.show_notice(super::not_launched(&refusal.error));
        }
        self.pending_refusal = request.refusal;
        request.launch
    }

    /// Starts the server if needed and connects again, forgetting the old
    /// session's state.
    /// Right after an upgrade this window was part of ended without a word, the connect starts no server (see
    /// `upgrade`).
    pub(super) fn restart(&mut self) {
        self.cut_retried = false;
        let start = self.upgrade.reconnect_start(Instant::now());
        if self.retry_request.is_some() {
            self.reconnect_as_launched(start);
        } else {
            self.reconnect_to(&AttachTo::Default, start);
        }
    }

    /// Connects again, attaching `attach` (a window with no workspace showing the Overview, for
    /// `AttachTo::Overview`), starting the server only as `start` allows, and forgetting the old session's state.
    pub(super) fn reconnect_to(&mut self, attach: &AttachTo, start: ServerStart) {
        let launch = self.reconnect_launch(attach, false);
        self.connect_again(attach, launch, None, start);
    }

    /// Connects again as this window was launched (once: its [`LaunchRequest`] is used up), after an upgrade this
    /// window ran; a window with no request left attaches `Default`. A connect that fails gives the request back
    /// ([`Self::request_failed`]).
    pub(super) fn reconnect_as_launched(&mut self, start: ServerStart) {
        match self.take_request() {
            Some(LaunchRequest {
                attach,
                launch,
                overview,
                ..
            }) => self.connect_again(&attach, launch, overview, start),
            None => self.reconnect_to(&AttachTo::Default, start),
        }
    }

    /// The request the next connect runs: one given back by a failed connect, else the window's own, now in
    /// flight until a connect succeeds.
    fn take_request(&mut self) -> Option<LaunchRequest> {
        let request = self
            .retry_request
            .take()
            .or_else(|| self.launch_request.take());
        self.pending_refusal = request.as_ref().and_then(|r| r.refusal.clone());
        self.request_in_flight.clone_from(&request);
        request
    }

    /// Once the live connection is welcomed the window has attached as it was launched: its launch request is used up,
    /// so a restart after it (Restart Now…) does not run the launch a second time. One atomic load.
    pub(super) fn forget_launch_once_welcomed(&mut self) {
        if matches!(&self.server, Server::Live(c) if c.proto().is_some()) {
            self.launch_request = None;
            self.pending_refusal = None;
        }
    }

    /// The connect that ran the request failed (a refused connect, or Restart Now's stop): the next try runs it.
    fn request_failed(&mut self) {
        if let Some(request) = self.request_in_flight.take() {
            self.retry_request = Some(request);
        }
    }

    /// Connects attaching `attach` with `launch`; `overview` opens once connected (an Overview attach opens it
    /// whatever is asked).
    fn connect_again(
        &mut self,
        attach: &AttachTo,
        launch: Option<LaunchSpec>,
        overview: Option<OverviewRequest>,
        start: ServerStart,
    ) {
        let rx = spawn_connect(
            &self.connect,
            attach.clone(),
            launch,
            self.client_env.clone(),
            start,
            &self.ctx,
            &self.trace,
        );
        self.reset(rx);
        self.expect_overview(attach, overview);
    }

    /// The connect after a reset attaches `attach` and opens `overview` once connected.
    fn expect_overview(&mut self, attach: &AttachTo, overview: Option<OverviewRequest>) {
        if *attach == AttachTo::Overview {
            self.expect_attach(attach);
            self.pending_overview = Some(overview.unwrap_or(OverviewRequest::Show));
        } else if overview.is_some() {
            self.pending_overview = overview;
        }
    }

    /// The connection failed for the reason `text` says, as the banner shows it.
    pub(super) fn connection_failed(&mut self, text: String) {
        self.server = Server::Failed(text);
    }

    /// Stops the older, incompatible server this window reached, then
    /// starts this version's and connects to it, forgetting the old
    /// session's state. The live connection moves to the background thread,
    /// so the server's pinned process handle outlives the closed socket.
    pub(super) fn restart_server(&mut self) {
        let server = std::mem::replace(&mut self.server, Server::Failed(String::new()));
        let (Server::Live(conn) | Server::Ended(conn, _)) = server else {
            // Nothing to stop (the banner offers this only with a connection).
            self.server = server;
            return;
        };
        self.cut_retried = false;
        // The older server goes, and an upgrade that failed against it with it.
        self.forget_upgrade_run();
        // What the window was launched for, as a reconnect after an upgrade asks it.
        let (attach, launch, overview) = match self.take_request() {
            Some(r) => (r.attach, r.launch, r.overview),
            None => (
                AttachTo::Default,
                self.reconnect_launch(&AttachTo::Default, false),
                None,
            ),
        };
        let rx = spawn_restart(
            conn,
            &self.connect,
            attach.clone(),
            launch,
            self.client_env.clone(),
            &self.ctx,
            &self.trace,
        );
        self.reset(rx);
        self.expect_overview(&attach, overview);
    }

    /// Waits on `rx` for the next connection: the connection is connecting again.
    pub(super) fn wait_for_connection(&mut self, rx: Receiver<Result<Connection, UiError>>) {
        self.server = Server::Connecting(rx);
    }

    /// The live connection ended as `state`: the window now shows the end.
    /// A connection replaced meanwhile (a reconnect) is left alone.
    ///
    /// A connection the server cut before its `Welcome` is tried again once, at once, with
    /// [`ServerStart::IfSocketGone`]: a server accepted it a moment ago, and such a cut is a server letting go. While
    /// its socket file stays (an upgrade's older server) a start would race the new server's bind, so the retry waits;
    /// once a connect finds no file (a clean exit) it starts a server. While the upgrade holds starts
    /// (`reconnect_start` is [`ServerStart::Never`]) the retry is `Never`. A second such cut shows the banner as any
    /// end does.
    pub(super) fn take_end(&mut self, state: ConnState) {
        let before_welcome = state == ConnState::ServerGone
            && matches!(&self.server, Server::Live(c) if c.proto().is_none());
        if before_welcome && !self.cut_retried {
            self.cut_retried = true;
            if let Server::Live(c) = &self.server {
                let attach = c.attach().clone();
                let start = if self.upgrade.reconnect_start(Instant::now()) == ServerStart::Never {
                    ServerStart::Never
                } else {
                    ServerStart::IfSocketGone
                };
                let launch = self.reconnect_launch(&attach, true);
                self.connect_again(&attach, launch, None, start);
                return;
            }
        }
        if !before_welcome {
            self.cut_retried = false;
        }
        let server = std::mem::replace(&mut self.server, Server::Failed(String::new()));
        self.server = match server {
            Server::Live(conn) => Server::Ended(conn, state),
            other @ (Server::Connecting(_) | Server::Ended(..) | Server::Failed(_)) => other,
        };
    }
}

/// A connection made before the window, as [`spawn_connect`]'s result, so
/// [`ClientApp::poll_server`] takes it up like any other.
pub(super) fn connected(conn: Connection) -> Receiver<Result<Connection, UiError>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    // Cannot fail: the receiver is alive and the channel empty.
    let _ = tx.send(Ok(conn));
    rx
}

/// What the window asks `connect` for: `attach`, `launch` and `env`, starting
/// the server as `start` allows, waking the window through `ctx`, stamping
/// arrivals in `trace`.
fn request(
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    env: ClientEnv,
    start: ServerStart,
    ctx: &egui::Context,
    trace: Arc<FrameStamps>,
) -> ConnectRequest {
    let wake = ctx.clone();
    ConnectRequest {
        attach,
        launch,
        env,
        repaint: Box::new(move || wake.request_repaint()),
        trace,
        start,
    }
}

/// Connects with the window's `connect` (which starts the server if needed
/// and `start` allows it) on a background thread; `launch` starts a workspace
/// the attach creates.
pub(super) fn spawn_connect(
    connect: &Connect,
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    env: ClientEnv,
    start: ServerStart,
    ctx: &egui::Context,
    trace: &Arc<FrameStamps>,
) -> Receiver<Result<Connection, UiError>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let (connect, ctx, trace) = (Arc::clone(connect), ctx.clone(), Arc::clone(trace));
    let spawned = thread::Builder::new().name("witty-connect".into()).spawn({
        let tx = tx.clone();
        move || {
            let r = connect(request(attach, launch, env, start, &ctx, trace));
            let _ = tx.send(r);
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        let _ = tx.send(Err(UiError::Io(e)));
    }
    rx
}

/// Stops the server `conn` reached, then connects with `connect` (starting
/// this version's server) attaching `attach` on a background thread; `launch` as for
/// [`spawn_connect`].
fn spawn_restart(
    conn: Connection,
    connect: &Connect,
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    env: ClientEnv,
    ctx: &egui::Context,
    trace: &Arc<FrameStamps>,
) -> Receiver<Result<Connection, UiError>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let (connect, ctx, trace) = (Arc::clone(connect), ctx.clone(), Arc::clone(trace));
    let spawned = thread::Builder::new().name("witty-restart".into()).spawn({
        let tx = tx.clone();
        move || {
            let stopped = conn.stop_server(STOP_GRACE);
            // The old server is gone (or was not stopped): let go of it.
            drop(conn);
            let r = match stopped {
                Ok(()) => connect(request(
                    attach,
                    launch,
                    env,
                    ServerStart::IfNoneAnswers,
                    &ctx,
                    trace,
                )),
                Err(e) => {
                    tracing::warn!(error = %e, "could not stop the old server");
                    Err(UiError::StopServer(e))
                }
            };
            let _ = tx.send(r);
            ctx.request_repaint();
        }
    });
    if let Err(e) = spawned {
        let _ = tx.send(Err(UiError::Io(e)));
    }
    rx
}

/// The banner text for a failed connect or restart.
fn failure_text(e: &UiError) -> String {
    match e {
        UiError::StopServer(cause) => format!("Could not stop the old Witty server: {cause}."),
        UiError::StartServer(cause) => format!("Could not start the Witty server: {cause}."),
        // The connect error's own text: `UiError::Connect`'s display repeats "could not connect".
        UiError::Connect(cause) => format!("Could not reach the Witty server: {cause}."),
        other @ (UiError::UntrustedPeer | UiError::Io(_)) => {
            format!("Could not reach the Witty server: {other}.")
        }
    }
}

#[cfg(test)]
mod tests;
