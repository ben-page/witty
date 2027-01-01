//! The takeover thread (`witty-takeover`): the older server's half of the takeover protocol
//! (`witty_protocol::handoff`), on the channel the keeper paired with the new server. It holds no router state: it
//! answers the new server's `Hello`, sends the state part, reads `Ready` or `Abort`, and on the router's word sends
//! `Released`, reporting each step to the router ([`TakeoverMsg::Peer`]). It also closes the control socket on
//! `Ready`, which can take a second, and opens it again if the router then gives the upgrade up. Its reads and writes
//! block: the router bounds every stage and, when a bound passes or it aborts, says `Abort` on the channel itself
//! ([`say_abort`]) and shuts it down, which ends any read or write here at once.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use witty_core::TerminalId;
use witty_platform::{SeqStream, recv_with_fds, send_with_fds, try_send_with_fds};
use witty_protocol::WireText;
use witty_protocol::handoff::{
    Chunk, TAKEOVER_CHUNK, TAKEOVER_MAX_FDS, TAKEOVER_MAX_PACKET, TAKEOVER_PROTO, Takeover, decode,
    encode,
};
use witty_term::ports::SharedTerm;

use super::TakeoverMsg;
use crate::BUILD;
use crate::router::RouterMsg;
use crate::router::messages::ControlSocket;

/// What the old server sends: its state as the upgrade began, and its listeners and locks.
pub(super) struct Outgoing {
    /// The saved layout, in witty-persist's format.
    pub(super) layout: Vec<u8>,
    /// Each terminal's emulator, in id order. Their readers are paused, so each screen is written as the upgrade
    /// found it, when its turn comes.
    pub(super) screens: Vec<(TerminalId, SharedTerm)>,
    /// The `server.sock` listener, the `hooks.sock` listener, `server.lock` and `state.lock`, in that order.
    pub(super) fds: [OwnedFd; 4],
    /// Answered once the layout saved as the upgrade began is on disk: a new server that skips the state part
    /// (another version) reads the layout from there.
    pub(super) saved: Receiver<()>,
    /// How long to wait for that save.
    pub(super) save_wait: Duration,
    /// Called after the new server's `Hello`, before the state part or `Refused` (`ServerConfig::takeover_hold`, a
    /// test seam; `None` in a shipped server).
    pub(super) hold: Option<Arc<dyn Fn() + Send + Sync>>,
    /// Let go of once the new server is ready, and taken again if the upgrade ends all the same.
    pub(super) control: ControlSocket,
}

/// What the takeover thread tells the router.
#[derive(Debug)]
pub(crate) enum PeerEvent {
    /// The state part is sent (or refused: the new server speaks another version of it); `Ready` is next.
    StateSent,
    /// The new server holds everything and is ready to take over. No agent's call is taken any more, and what became
    /// of the last replies was reported before this.
    Ready {
        /// Whether it kept the layout it was sent.
        kept_layout: bool,
    },
    /// The upgrade cannot go on: the new server gave up, closed the channel or broke the protocol.
    Failed(String),
}

/// The router's side of a running takeover thread.
pub(super) struct Thread {
    /// Sent once the windows were told to relaunch and the listeners released: the thread sends `Released`.
    /// Dropped, the thread ends without it.
    pub(super) release: Sender<()>,
    /// The thread's answer to `release`: whether `Released` was sent.
    pub(super) released: Receiver<bool>,
}

/// Starts the takeover thread of handoff `id` on `channel`, reporting to `router`.
///
/// # Errors
/// The thread could not start.
pub(super) fn spawn(
    id: u64,
    channel: Arc<SeqStream>,
    out: Outgoing,
    router: Sender<RouterMsg>,
    #[cfg(feature = "testing")] refuse: bool,
) -> std::io::Result<Thread> {
    #[cfg(feature = "testing")]
    if refuse {
        return Err(std::io::Error::other("injected thread creation failure"));
    }
    let (release, release_rx) = crossbeam_channel::bounded(1);
    let (released_tx, released) = crossbeam_channel::bounded(1);
    thread::Builder::new()
        .name("witty-takeover".into())
        .spawn(move || {
            let _span = tracing::info_span!("takeover", id).entered();
            let report = |event| {
                let _ = router.send(RouterMsg::Takeover(TakeoverMsg::Peer { id, event }));
            };
            if let Err(why) = converse(id, &channel, out, &report, &release_rx, &released_tx) {
                report(PeerEvent::Failed(why));
            }
        })?;
    Ok(Thread { release, released })
}

/// The conversation, from the new server's `Hello` to `Released`. `Err` says why it cannot go on.
fn converse(
    id: u64,
    channel: &SeqStream,
    out: Outgoing,
    report: &impl Fn(PeerEvent),
    release: &Receiver<()>,
    released: &Sender<bool>,
) -> Result<(), String> {
    let control = out.control.clone();
    let mut buf = vec![0u8; TAKEOVER_MAX_PACKET];
    let proto = match recv(channel, &mut buf)? {
        Takeover::Hello { proto } => proto,
        other => return Err(format!("the new server said {} before Hello", other.name())),
    };
    if let Some(hold) = &out.hold {
        hold();
    }
    if let Err(RecvTimeoutError::Timeout) = out.saved.recv_timeout(out.save_wait) {
        tracing::warn!(wait = ?out.save_wait, "the layouts were not saved in time; handing over anyway");
    }
    if proto == TAKEOVER_PROTO {
        send_state(channel, out)?;
    } else {
        tracing::info!(
            theirs = proto,
            ours = TAKEOVER_PROTO,
            "the new server speaks another state part; it gets none"
        );
        send(
            channel,
            &Takeover::Refused {
                proto: TAKEOVER_PROTO,
            },
            &[],
        )?;
    }
    report(PeerEvent::StateSent);
    match recv(channel, &mut buf)? {
        Takeover::Ready { kept_layout } => {
            control.release(id);
            report(PeerEvent::Ready { kept_layout });
        }
        Takeover::Abort { reason } => return Err(format!("the new server gave up: {reason}")),
        other => {
            return Err(format!(
                "the new server said {} instead of Ready",
                other.name()
            ));
        }
    }
    // The router relaunches its windows and stops listening first; it drops the sender if it never gets that far.
    if release.recv().is_ok() {
        let sent = send(channel, &Takeover::Released, &[]);
        if let Err(e) = &sent {
            tracing::warn!(error = %e, "could not send Released");
        }
        let _ = released.send(sent.is_ok());
    } else {
        control.listen_again(id);
    }
    Ok(())
}

/// `Welcome`, the layout, each terminal's screen, the listeners and locks, then `StateDone`.
fn send_state(channel: &SeqStream, out: Outgoing) -> Result<(), String> {
    send(
        channel,
        &Takeover::Welcome {
            proto: TAKEOVER_PROTO,
            build: WireText::cut(BUILD),
        },
        &[],
    )?;
    send_chunks(channel, &out.layout, |chunk, last| Takeover::Layout {
        chunk,
        last,
    })?;
    for (t, term) in out.screens {
        let vt = term.with(|s| s.state_as_vt());
        let terminal = witty_protocol::TerminalId(t.get());
        send_chunks(channel, &vt, |chunk, last| Takeover::Screen {
            terminal,
            chunk,
            last,
        })?;
    }
    let fds: Vec<BorrowedFd<'_>> = out.fds.iter().map(AsFd::as_fd).collect();
    send(channel, &Takeover::Listeners, &fds)?;
    send(channel, &Takeover::StateDone, &[])
}

/// Sends `bytes` in chunks of at most [`TAKEOVER_CHUNK`], each made a message by `msg`, the last one marked; at least
/// one, so that empty bytes still end.
fn send_chunks(
    channel: &SeqStream,
    bytes: &[u8],
    msg: impl Fn(Chunk, bool) -> Takeover,
) -> Result<(), String> {
    let count = bytes.len().div_ceil(TAKEOVER_CHUNK).max(1);
    for (i, part) in bytes
        .chunks(TAKEOVER_CHUNK)
        .chain(bytes.is_empty().then_some(&[][..]))
        .enumerate()
    {
        let chunk = Chunk::try_new(part.to_vec()).map_err(|e| e.to_string())?;
        send(channel, &msg(chunk, i + 1 == count), &[])?;
    }
    Ok(())
}

/// Sends `msg` with `fds` as one packet.
pub(super) fn send(
    channel: &SeqStream,
    msg: &Takeover,
    fds: &[BorrowedFd<'_>],
) -> Result<(), String> {
    let bytes = encode(msg).map_err(|e| format!("could not encode {}: {e}", msg.name()))?;
    send_with_fds(channel, &bytes, fds).map_err(|e| format!("could not send {}: {e}", msg.name()))
}

/// Tells the new server that the upgrade is over, `why`, just before the router shuts the channel down: a channel that
/// only closes, and this process's exit, read to a server that said `Ready` as a lost `Released`. For the router, so it
/// never waits, though the thread may be sending too: a full channel means the new server has not read the state part
/// to its end, so it has not said `Ready`, and the closed channel is a failure to it.
pub(super) fn say_abort(channel: &SeqStream, why: &str) {
    let abort = Takeover::Abort {
        reason: WireText::cut(why),
    };
    let sent = encode(&abort)
        .map_err(|e| e.to_string())
        .and_then(|bytes| try_send_with_fds(channel, &bytes, &[]).map_err(|e| e.to_string()));
    match sent {
        Ok(true) => {}
        Ok(false) => tracing::debug!("the channel is full; the new server is not told Abort"),
        // A new server that gave up first has closed it.
        Err(e) => tracing::debug!(error = %e, "Abort did not reach the new server"),
    }
}

/// The new server's next message. It sends no descriptors: a packet with some is a broken protocol.
fn recv(channel: &SeqStream, buf: &mut [u8]) -> Result<Takeover, String> {
    let (n, fds) = recv_with_fds(channel, buf, TAKEOVER_MAX_FDS)
        .map_err(|e| format!("could not read from the new server: {e}"))?;
    if n == 0 && fds.is_empty() {
        return Err("the new server closed the channel".to_owned());
    }
    let msg: Takeover =
        decode(&buf[..n]).map_err(|e| format!("the new server sent what cannot be read: {e}"))?;
    if !fds.is_empty() {
        return Err(format!(
            "the new server sent descriptors with {}",
            msg.name()
        ));
    }
    Ok(msg)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use std::path::Path;

    use witty_agents::{AgentCmd, AgentService, ControlSink};
    use witty_core::{AdapterId, LaunchPlan, LaunchRequest};
    use witty_platform::seq_pair;

    use super::*;
    use crate::router::RouterInbox;
    use crate::router::agents::tests::Recorder;
    use crate::router::test_support::LIVENESS;

    /// An agent host that tells the router of the last lost reply as its control socket closes.
    struct Host(Recorder, Sender<RouterMsg>);

    /// What stands for that report.
    fn lost_reply() -> RouterMsg {
        RouterMsg::TermEvents(TerminalId::from(1))
    }

    impl AgentService for Host {
        fn send(&self, cmd: AgentCmd) {
            self.0.send(cmd);
        }

        fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan> {
            self.0.launch_plan(adapter, req)
        }

        fn listen_control(&self, path: &Path, sink: Arc<dyn ControlSink>) -> bool {
            self.0.listen_control(path, sink)
        }

        fn release_control(&self) {
            self.0.release_control();
            let _ = self.1.send(lost_reply());
        }
    }

    /// Handoff 1 with a new server that is ready, once the router was told so: its thread, the host with the control
    /// socket, and the new server's end of the channel.
    fn ready() -> (Thread, Arc<Host>, SeqStream) {
        let (ours, theirs) = seq_pair().expect("pair");
        let (router, told) = crossbeam_channel::unbounded();
        let host = Arc::new(Host(Recorder::default(), router.clone()));
        host.0.open_control_after(0);
        let inbox = RouterInbox::new().sender();
        let control = ControlSocket::new(host.clone(), Some("control.sock".into()), &inbox);
        control.listen();
        let null = || OwnedFd::from(std::fs::File::open("/dev/null").expect("/dev/null"));
        let out = Outgoing {
            layout: Vec::new(),
            screens: Vec::new(),
            fds: [null(), null(), null(), null()],
            saved: crossbeam_channel::never(),
            save_wait: Duration::ZERO,
            hold: None,
            control,
        };
        let thread = spawn(
            1,
            Arc::new(ours),
            out,
            router,
            #[cfg(feature = "testing")]
            false,
        )
        .expect("spawn");
        let hello = Takeover::Hello {
            proto: TAKEOVER_PROTO,
        };
        send(&theirs, &hello, &[]).expect("Hello");
        let next = || told.recv_timeout(LIVENESS).expect("a report");
        let step = |m| match m {
            RouterMsg::Takeover(TakeoverMsg::Peer { event, .. }) => event,
            _ => panic!("not a report of the thread"),
        };
        assert!(matches!(step(next()), PeerEvent::StateSent));
        assert!(host.0.takes_calls(), "until the new server is ready");
        send(&theirs, &Takeover::Ready { kept_layout: true }, &[]).expect("Ready");
        assert!(matches!(next(), RouterMsg::TermEvents(_)), "the lost reply");
        assert!(matches!(step(next()), PeerEvent::Ready { .. }));
        (thread, host, theirs)
    }

    /// The router saves the messages when it is told `Ready`: no call may come after that, nor the news of a lost reply.
    #[test]
    fn the_control_socket_is_closed_before_the_router_hears_ready() {
        let (thread, host, _theirs) = ready();
        assert!(!host.0.takes_calls());
        thread.release.send(()).expect("the thread waits");
        assert_eq!(thread.released.recv_timeout(LIVENESS), Ok(true));
        assert!(!host.0.takes_calls(), "it is the new server's");
    }

    /// A bound that passes, or a stop, as the new server says `Ready`: the old one serves on, with its control socket.
    #[test]
    fn an_abort_after_ready_opens_the_control_socket_again() {
        let (thread, host, _theirs) = ready();
        drop(thread.release);
        // Disconnected as the thread ends.
        let ended = thread.released.recv_timeout(LIVENESS);
        assert_eq!(ended, Err(RecvTimeoutError::Disconnected));
        assert!(host.0.takes_calls());
    }

    /// Every chunk the old server sends of `bytes`, as the new one reads them.
    fn chunks_of(bytes: &[u8]) -> Vec<(usize, bool)> {
        let (old, new) = seq_pair().expect("pair");
        let sender = {
            let bytes = bytes.to_vec();
            thread::spawn(move || {
                send_chunks(&old, &bytes, |chunk, last| Takeover::Layout { chunk, last })
            })
        };
        let mut buf = vec![0u8; TAKEOVER_MAX_PACKET];
        let mut got = Vec::new();
        loop {
            match recv(&new, &mut buf).expect("a chunk") {
                Takeover::Layout { chunk, last } => {
                    got.push((chunk.len(), last));
                    if last {
                        break;
                    }
                }
                other => panic!("not a chunk: {other:?}"),
            }
        }
        sender.join().expect("sender").expect("sent");
        got
    }

    /// Bytes go in chunks of at most `TAKEOVER_CHUNK`, the last marked; empty bytes still end, with one empty chunk.
    #[test]
    fn bytes_go_in_capped_chunks_and_the_last_is_marked() {
        assert_eq!(chunks_of(&[]), [(0, true)]);
        assert_eq!(chunks_of(&[1; 10]), [(10, true)]);
        assert_eq!(
            chunks_of(&vec![1; TAKEOVER_CHUNK]),
            [(TAKEOVER_CHUNK, true)]
        );
        assert_eq!(
            chunks_of(&vec![1; 2 * TAKEOVER_CHUNK + 1]),
            [(TAKEOVER_CHUNK, false), (TAKEOVER_CHUNK, false), (1, true)]
        );
    }
}
