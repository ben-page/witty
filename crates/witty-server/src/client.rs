//! Per-client wiring: the shared socket, the reader thread, and the channels
//! between the reader, the router and the session thread.
//!
//! Message paths:
//! - reader → session (`Control`, bounded): `Pace` and `FrameDone` go straight
//!   to the pacer without a router hop. The channel is bounded so a client
//!   that floods acks while not reading its socket only blocks its own reader.
//! - reader → router (`RouterMsg`, unbounded): every other command.
//! - router → session ([`Outbox`]): views, replies, visibility, queries, ops
//!   (scrolls and resizes) and `Sync`s.
//!   The router never blocks on a slow client. Workspace views, the workspace list, the
//!   Recently closed list, the Overview and busy flags are coalesced: a newer one replaces one
//!   not yet written, so a client that reads slowly (or not at all) gets the latest of each.
//!   Program notifications wait beside them and are written just before the
//!   Overview, so no Overview queued after a notification overtakes it.
//!   Every other message is counted, and so are a query, an op, a `Sync` and a
//!   `Show`, each from its hand-over until the session takes it from its queue
//!   (a query until its answer is written, an op until it is done, a `Sync`
//!   until its `Synced` is written). Each weighs what it holds: a message its
//!   encoded size, a query its own size and text, a `Show` its list, each plus
//!   a queue slot; an op the slot alone, which holds all of it. A `Forget`
//!   (one per terminal exit), a `Close` (the last message) and a `Latest` (at
//!   most one queued, its contents counted or coalesced) are not counted. A
//!   client whose backlog is over [`queue::MAX_QUEUED_BYTES`] or [`queue::MAX_QUEUED_MSGS`] is
//!   refused and dropped by the router, so a client that stops reading cannot
//!   grow the server without bound.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

mod queue;

pub use queue::QueueBudget;
pub(crate) use queue::{Inbox, Latest, Outbox, Outgoing, Shown, outbox};

use std::io::{self, Read, Write};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use crossbeam_channel::{Sender, bounded};
use parking_lot::Mutex;
use witty_core::WindowId;
use witty_platform::{Stream, set_read_timeout, shutdown_stream, shutdown_stream_write};
use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, LaunchSpec, ServerMsg, cap_refusal, validate_client_msg,
};

use crate::damage::ClientDamage;
use crate::latency::KeyStamps;
use crate::router::RouterMsg;
use crate::session::Session;

/// Most `Pace`/`FrameDone` messages queued between reader and session.
const CONTROL_QUEUE: usize = 256;

/// A connected socket shared by a client's reader and session threads
/// (`&Stream` is both `Read` and `Write`).
#[derive(Clone)]
pub(crate) struct SharedStream {
    stream: Arc<Stream>,
    /// While set, every read waits at most until this instant (the handshake
    /// deadline, shared by all clones), however slowly the peer sends.
    deadline: Arc<Mutex<Option<Instant>>>,
}

impl SharedStream {
    pub(crate) fn new(s: Stream) -> Self {
        Self {
            stream: Arc::new(s),
            deadline: Arc::new(Mutex::new(None)),
        }
    }

    pub(crate) fn get(&self) -> &Stream {
        &self.stream
    }

    /// Bounds every later read to end by `at`; `None` lifts the bound (the
    /// caller also clears the socket's read timeout).
    pub(crate) fn set_deadline(&self, at: Option<Instant>) {
        *self.deadline.lock() = at;
    }

    /// Ends the connection in both directions, waking a blocked reader or
    /// writer. Errors mean the peer is already gone.
    pub(crate) fn shutdown(&self) {
        let _ = shutdown_stream(&self.stream);
    }

    /// Ends the writing half: the peer reads what was written, then the end
    /// of the stream, while this side can still read what the peer sends.
    ///
    /// # Errors
    /// The `shutdown` call failed (for example, the peer is already gone).
    pub(crate) fn shutdown_write(&self) -> io::Result<()> {
        shutdown_stream_write(&self.stream)
    }
}

impl Read for SharedStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let deadline = *self.deadline.lock();
        if let Some(at) = deadline {
            let left = at.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(io::ErrorKind::TimedOut.into());
            }
            set_read_timeout(&self.stream, Some(left))?;
        }
        (&*self.stream).read(buf)
    }
}

impl Write for SharedStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self.stream).write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self.stream).flush()
    }
}

/// The router's hold on a client's connection: all it can do with it is cut
/// it. It names no socket: production's cuts the client's socket (see
/// [`Hangup::socket`]); a test's does what the test needs.
#[derive(Clone)]
pub(crate) struct Hangup(Arc<dyn Fn() + Send + Sync>);

impl Hangup {
    /// Shuts `stream` down in both directions when cut, waking its
    /// session's blocked write and its reader.
    pub(crate) fn socket(stream: SharedStream) -> Self {
        Self(Arc::new(move || stream.shutdown()))
    }

    /// Runs `cut` when cut: a test's connection.
    #[cfg(test)]
    pub(crate) fn new(cut: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(cut))
    }

    /// Ends the connection.
    pub(crate) fn shutdown(&self) {
        (self.0)();
    }
}

/// Pacing feedback from the reader to the session.
pub(crate) enum Control {
    Pace(f32),
    FrameDone { seq: u64, draw_ms: f32 },
}

/// The router's handle on a client.
pub(crate) struct ClientLink {
    pub(crate) window: WindowId,
    pub(crate) out: Outbox,
    pub(crate) damage: Arc<ClientDamage>,
    /// Cuts the connection.
    pub(crate) hangup: Hangup,
    /// The workspace the client asked to show.
    pub(crate) attach: AttachTo,
    /// What the first tab runs when the attach creates a workspace. Boxed:
    /// it would otherwise make every [`RouterMsg`] larger.
    pub(crate) launch: Option<Box<LaunchSpec>>,
    /// The client's `DBUS_SESSION_BUS_ADDRESS`, if it sent one: where the tray helper connects.
    pub(crate) session_bus: Option<String>,
    /// Asked to show the Overview once it attaches as an Overview window, wherever that attach runs: a plain attach
    /// whose wait for the relaunched windows ended without them (`router::reattach`).
    pub(crate) show_overview: bool,
    /// A launch's handoff that no window took ([`attach_instead`](Self::attach_instead)): its window starts as having
    /// said single window mode, which the launch read from the settings, whenever the attach runs (`router::attach`).
    pub(crate) handoff: bool,
    /// The session thread, so the router can wait for a closing client's last
    /// message to be written before the server exits.
    pub(crate) session: thread::JoinHandle<()>,
}

impl ClientLink {
    /// Attaches as `to` in place of what the client asked; a launch's handoff is remembered as one.
    pub(crate) fn attach_instead(&mut self, to: AttachTo) {
        self.handoff |= matches!(self.attach, AttachTo::Handoff { .. });
        self.attach = to;
    }
}

/// Starts the session and reader threads of a client that completed the
/// handshake, and registers it with the router. `reader` keeps any bytes the
/// client sent after `Attach`.
#[expect(
    clippy::too_many_arguments,
    reason = "the handshake's results, each passed on once; a struct would only rename them"
)]
pub(crate) fn start(
    window: WindowId,
    attach: AttachTo,
    launch: Option<LaunchSpec>,
    session_bus: Option<String>,
    stream: &SharedStream,
    reader: FrameReader<SharedStream>,
    router: &Sender<RouterMsg>,
    epoch: Instant,
    budget: QueueBudget,
    latency: Arc<KeyStamps>,
) -> io::Result<()> {
    let (out_tx, inbox) = outbox(budget);
    let (wake_tx, wake_rx) = bounded(1);
    let (ctl_tx, ctl_rx) = bounded(CONTROL_QUEUE);
    let damage = Arc::new(ClientDamage::new(wake_tx));
    let session = Session::new(
        window,
        stream.clone(),
        inbox,
        ctl_rx,
        wake_rx,
        Arc::clone(&damage),
        epoch,
        latency,
        router.clone(),
    );
    let session = thread::Builder::new()
        .name(format!("witty-session-{}", window.get()))
        .spawn(move || session.run())?;
    let link = ClientLink {
        window,
        out: out_tx.clone(),
        damage,
        hangup: Hangup::socket(stream.clone()),
        attach,
        launch: launch.map(Box::new),
        session_bus,
        show_overview: false,
        handoff: false,
        session,
    };
    if router.send(RouterMsg::Attach(link)).is_err() {
        // The router has ended: the server is exiting.
        stream.shutdown();
        return Ok(());
    }
    let reader_router = router.clone();
    let spawned = thread::Builder::new()
        .name(format!("witty-client-read-{}", window.get()))
        .spawn(move || read_loop(window, reader, &reader_router, &ctl_tx, &out_tx));
    if let Err(e) = spawned {
        let _ = router.send(RouterMsg::ClientGone(window));
        return Err(e);
    }
    Ok(())
}

/// Reports the client gone when dropped, so even a panicking reader thread
/// lets the router detach the client.
struct GoneOnDrop<'a> {
    window: WindowId,
    router: &'a Sender<RouterMsg>,
}

impl Drop for GoneOnDrop<'_> {
    fn drop(&mut self) {
        let _ = self.router.send(RouterMsg::ClientGone(self.window));
    }
}

/// The notice for a client message the server ignored: `why` is a cap refusal (naming the message) or a
/// validation error.
fn invalid_notice(why: &impl std::fmt::Display) -> ServerMsg {
    ServerMsg::notice(format!("ignored an invalid message: {why}"))
}

/// Decodes and validates client messages until the connection ends, then
/// reports the client gone. A value over its cap ([`cap_refusal`]) or a message the validator refuses is ignored
/// with a notice; a malformed or oversized frame drops the client.
#[allow(clippy::too_many_lines)] // One exhaustive match of validated client messages.
fn read_loop(
    window: WindowId,
    mut reader: FrameReader<SharedStream>,
    router: &Sender<RouterMsg>,
    ctl: &Sender<Control>,
    out: &Outbox,
) {
    let _span = tracing::info_span!("client", window = window.get()).entered();
    let _gone = GoneOnDrop { window, router };
    loop {
        let msg = match reader.read_msg::<ClientMsg>() {
            Ok(Some(m)) => m,
            Ok(None) => break,
            Err(e) if cap_refusal(&e).is_some() => {
                // A value over its cap in a well-formed frame: the reader consumed the frame, so the message is
                // ignored with the notice an invalid one gets and the connection reads on.
                tracing::debug!(error = %e, "over-cap client message ignored");
                if !out.msg(invalid_notice(&e)) {
                    break;
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                // A frame that does not decode (or is too long): the client
                // is dropped for it, which is worth a line at the default level.
                tracing::warn!(error = %e, "dropping a client: undecodable frame");
                break;
            }
            Err(e) => {
                tracing::debug!(error = %e, "client read ended");
                break;
            }
        };
        if let Err(e) = validate_client_msg(&msg) {
            tracing::debug!(error = %e, "invalid client message ignored");
            if !out.msg(invalid_notice(&e)) {
                break;
            }
            continue;
        }
        let delivered = match msg {
            ClientMsg::Pace { refresh_hz } => ctl.send(Control::Pace(refresh_hz)).is_ok(),
            ClientMsg::FrameDone { seq, draw_ms } => {
                ctl.send(Control::FrameDone { seq, draw_ms }).is_ok()
            }
            // Only the handshake acts on these.
            ClientMsg::Hello { .. } | ClientMsg::Attach { .. } => true,
            // The router handles the rest.
            other @ (ClientMsg::Paste { .. }
            | ClientMsg::PasteRaw { .. }
            | ClientMsg::Resize { .. }
            | ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Mouse { .. }
            | ClientMsg::NewTab { .. }
            | ClientMsg::Split { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::OpenGit { .. }
            | ClientMsg::GitPage { .. }
            | ClientMsg::CreateWorkspaceIn { .. }
            | ClientMsg::MoveWorkspace { .. }
            | ClientMsg::GitAction { .. }
            | ClientMsg::GitRead { .. }
            | ClientMsg::SelectTab { .. }
            | ClientMsg::MoveTab { .. }
            | ClientMsg::RenameTab { .. }
            | ClientMsg::ReopenClosed { .. }
            | ClientMsg::QuitAll
            | ClientMsg::Detach
            | ClientMsg::SetRatio { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::ClaimDroppedTab { .. }
            | ClientMsg::ToggleScratch
            | ClientMsg::PromoteScratch
            | ClientMsg::Launch { .. }
            | ClientMsg::SetPrefs(_)
            | ClientMsg::SetWittyMode { .. }
            | ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::RenameWorkspace { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::MarkSeen { .. }
            | ClientMsg::ActivityOutput { .. }
            | ClientMsg::Consent { .. }
            | ClientMsg::SubscribeOverview { .. }
            | ClientMsg::Preview { .. }
            | ClientMsg::Reveal { .. }
            | ClientMsg::SetAttention { .. }
            | ClientMsg::WindowFocused { .. }
            | ClientMsg::ShowOverview { .. }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::FocusReport { .. }
            | ClientMsg::SelectRange { .. }
            | ClientMsg::Span { .. }
            | ClientMsg::Search { .. }
            | ClientMsg::SearchVisible { .. }
            | ClientMsg::ScrollTo { .. }
            | ClientMsg::ScrollToOffset { .. }
            | ClientMsg::MarkAllSeen
            | ClientMsg::PromotePane { .. }
            | ClientMsg::EndWorkspace { .. }
            | ClientMsg::RaiseWorkspace { .. }
            | ClientMsg::AnswerHeld { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. }
            | ClientMsg::LinkAt { .. }
            | ClientMsg::Sync { .. }) => router.send(RouterMsg::FromClient(window, other)).is_ok(),
        };
        if !delivered {
            break;
        }
    }
}
