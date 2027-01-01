//! The takeover thread of an upgrade's new server (`witty-takeover`): the newer server's half of the takeover protocol
//! (`witty_protocol::handoff`), on the channel the keeper paired it with the older server. It holds no router state:
//! it says `Hello`, receives the state part (or the older server's refusal of it, and then reads the layouts from
//! disk), takes the terminals from the keeper and reports them; on the router's word it says `Ready`, waits for
//! `Released`, then for the listeners (those handed over, or its own, bound once the older server has exited), and,
//! holding them, installs this build's shell integration scripts and reads the messages between agents and the user's
//! answers about them, reporting each step ([`TakeoverMsg::Incoming`]). The older server's `Abort` ends the takeover
//! wherever it comes; a channel it closed without one, its process gone after `Ready`, counts as `Released`. Its reads
//! block: the router bounds each stage and shuts the channel down when a bound passes or it gives up, which ends a read
//! here at once.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::os::fd::OwnedFd;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};
use witty_agents::{AgentService, LastSave};
use witty_core::messaging::{AgentProcess, SavedMailbox};
use witty_core::{SavedLayout, TerminalId};
use witty_platform::{ProcessHandle, SeqStream, listener_from_fd, recv_with_fds};
use witty_protocol::WireText;
use witty_protocol::handoff::{TAKEOVER_MAX_FDS, TAKEOVER_MAX_PACKET, Takeover, decode};
use witty_pty::IntegrationDir;

use super::peer::send;
use super::{TakeoverMsg, server_process};
use crate::persist::{Loader, STORE_WAIT};
use crate::router::RouterMsg;
use crate::{
    BindOwn, InstallIntegration, Listeners, Orphan, ServerLocks, TakeoverStage, TerminalKeeper,
};

/// How long the new server waits for the older server's process to exit once it let go of everything, before it
/// binds listeners of its own (or takes over after a `Ready` the older server answered by exiting).
pub(super) const OLD_EXIT_WAIT: Duration = Duration::from_secs(5);
/// The most bytes of a layout the older server sends.
const MAX_LAYOUT_BYTES: usize = 64 * 1024 * 1024;
/// The most bytes of one terminal's screen the older server sends.
const MAX_SCREEN_BYTES: usize = 128 * 1024 * 1024;

/// What the takeover thread of an upgrade's new server tells the router.
pub(crate) enum IncomingEvent {
    /// The state part (or its refusal) and the terminals from the keeper: what the router builds and restores.
    Received(Box<Received>),
    /// The older server said `Released`, or exited after `Ready`: it let go of everything. The listeners follow.
    Released,
    /// The listeners to serve on, or why there are none, and this build's shell integration scripts, installed once
    /// the listeners were this server's (`None` without listeners, or when they could not be installed).
    Bound {
        listeners: Result<Listeners, String>,
        integration: Option<IntegrationDir>,
        mailbox: LastMessages,
    },
    /// The takeover cannot go on: the older server said `Abort`, closed the channel or broke the protocol.
    Failed(String),
}

/// The messages between agents, read once the older server let go of everything.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum LastMessages {
    /// All of them: the older server's last save, or none at all, since it had no messages. No
    /// file and a file without messages, agents or pairs count the same.
    Whole(SavedMailbox),
    /// The older server's last save failed, came too late or was never made: what was sent and decided since this copy is
    /// missing.
    Older(SavedMailbox),
    /// They could not be read, and why.
    Unread(String),
}

impl LastMessages {
    /// What `read` gave, the messages of an older server that is process `old`.
    fn of(read: Result<SavedMailbox, String>, old: Option<AgentProcess>) -> Self {
        match read {
            Ok(saved) if saved == SavedMailbox::default() => Self::Whole(saved),
            Ok(saved) if old.is_some() && saved.handed_over_by == old => Self::Whole(saved),
            Ok(saved) => Self::Older(saved),
            Err(why) => Self::Unread(why),
        }
    }
}

impl fmt::Debug for IncomingEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Received(r) => write!(f, "Received({} terminals)", r.terminals.len()),
            Self::Released => f.write_str("Released"),
            Self::Bound {
                listeners: Ok(_), ..
            } => f.write_str("Bound"),
            Self::Bound {
                listeners: Err(why),
                ..
            }
            | Self::Failed(why) => write!(f, "Failed({why})"),
        }
    }
}

/// What the older server and the keeper handed over, before anything is built.
pub(crate) struct Received {
    /// The layouts to restore.
    pub(super) layout: LayoutIn,
    /// Each terminal's screen as VT; empty when the older server sent no state part.
    pub(super) screens: BTreeMap<TerminalId, Vec<u8>>,
    /// The terminals the keeper handed over.
    pub(super) terminals: Vec<Orphan>,
}

/// Where the layouts to restore come from.
pub(super) enum LayoutIn {
    /// The state part, as bytes in witty-persist's format.
    Sent(Vec<u8>),
    /// The older server speaks another state part: the layouts on disk, saved there as the upgrade began, or why
    /// there are none.
    Disk(Result<SavedLayout, String>),
}

/// What the thread needs besides the channel.
pub(super) struct Context {
    /// The older server's pid: whose terminals to take, whose exit to wait for.
    pub(super) old: u32,
    /// The takeover version to say in `Hello` and expect in `Welcome` (`Upgrade::speaks`).
    pub(super) speaks: u32,
    pub(super) keeper: Arc<dyn TerminalKeeper>,
    pub(super) loader: Loader,
    /// Takes the user's answers about messages, once the older server left them.
    pub(super) agents: Arc<dyn AgentService>,
    pub(super) bind_own: BindOwn,
    /// Installs the shell integration scripts, once the listeners are this server's.
    pub(super) install_integration: InstallIntegration,
    /// The router's word to say `Ready`, with its `kept_layout`; disconnected when the router gave up.
    pub(super) ready: Receiver<bool>,
    /// Where to give up on purpose (the abort tests); the thread's own stages are `Ready` and `Released`.
    pub(super) fail_at: Option<TakeoverStage>,
}

/// Why a takeover given up on purpose at `stage` (`Upgrade::fail_at`) did not happen.
pub(super) fn injected(stage: TakeoverStage) -> String {
    format!("an abort injected at {}", stage.name())
}

/// Starts the takeover thread of takeover `id` on `channel`, reporting to `router`.
///
/// # Errors
/// The thread could not start.
pub(super) fn spawn(
    id: u64,
    channel: Arc<SeqStream>,
    cx: Context,
    router: Sender<RouterMsg>,
) -> std::io::Result<()> {
    thread::Builder::new()
        .name("witty-takeover".into())
        .spawn(move || {
            let _span = tracing::info_span!("takeover", id).entered();
            let report = |event| {
                let _ = router.send(RouterMsg::Takeover(TakeoverMsg::Incoming { id, event }));
            };
            if let Err(why) = converse(&channel, cx, &report) {
                report(IncomingEvent::Failed(why));
            }
        })
        .map(drop)
}

/// Says `Hello` and reads the answer. An older server that refuses says `Abort` and closes the channel at once: it can
/// be gone before `Hello` is sent, and what it said is there to read all the same.
fn greet(
    channel: &SeqStream,
    speaks: u32,
    buf: &mut [u8],
) -> Result<Option<(Takeover, Vec<OwnedFd>)>, String> {
    let sent = send(channel, &Takeover::Hello { proto: speaks }, &[]);
    match (sent, recv(channel, buf)) {
        (Err(why), Ok(None) | Err(_)) => Err(why),
        (_, answer) => answer,
    }
}

/// The conversation, from `Hello` to the listeners. `Err` says why it cannot go on.
fn converse(
    channel: &SeqStream,
    cx: Context,
    report: &impl Fn(IncomingEvent),
) -> Result<(), String> {
    // Opened first: by the time its exit matters, the pid might name another process.
    let old = ProcessHandle::open(cx.old)
        .inspect_err(
            |e| tracing::warn!(pid = cx.old, error = %e, "cannot watch the old server's exit"),
        )
        .ok();
    let old_process = server_process(cx.old);
    let mut buf = vec![0u8; TAKEOVER_MAX_PACKET];
    let (layout, screens, handed) = match greet(channel, cx.speaks, &mut buf)? {
        Some((Takeover::Welcome { proto, build }, _)) if proto == cx.speaks => {
            tracing::info!(old_build = %build, "the old server hands its state over");
            let state = receive_state(channel, &mut buf)?;
            (
                LayoutIn::Sent(state.layout),
                state.screens,
                Some(state.listeners),
            )
        }
        Some((Takeover::Refused { proto }, _)) => {
            tracing::info!(
                theirs = proto,
                ours = cx.speaks,
                "the old server speaks another state part; the layouts come from disk, the screens start blank"
            );
            let disk = cx.loader.layouts(STORE_WAIT);
            (LayoutIn::Disk(disk), BTreeMap::new(), None)
        }
        Some((other, _)) => {
            return Err(unexpected(&other, "in answer to Hello"));
        }
        None => return Err("the old server closed the channel".to_owned()),
    };
    // The older server starts no terminal from its handoff on: one take gets every one. A list not known to be
    // whole is an abort (fallback step 4): a terminal missing from it would be hung up when the older server exits.
    let terminals = cx
        .keeper
        .take_terminals(cx.old)
        .map_err(|e| e.to_string())?;
    report(IncomingEvent::Received(Box::new(Received {
        layout,
        screens,
        terminals,
    })));
    let Ok(kept_layout) = cx.ready.recv() else {
        // The router gave up, and tells the older server.
        return Ok(());
    };
    // The go-ahead given, the router tells the older server nothing more: the abort is said here, in `Ready`'s place.
    if cx.fail_at == Some(TakeoverStage::Ready) {
        let why = injected(TakeoverStage::Ready);
        let abort = Takeover::Abort {
            reason: WireText::cut(&why),
        };
        send(channel, &abort, &[])?;
        return Err(why);
    }
    send(channel, &Takeover::Ready { kept_layout }, &[])?;
    match recv(channel, &mut buf) {
        Ok(Some((Takeover::Released, _))) => {}
        Ok(Some((other, _))) => {
            return Err(unexpected(&other, "instead of Released"));
        }
        Ok(None) | Err(_) if exited_within(old.as_ref(), OLD_EXIT_WAIT) => {
            tracing::warn!(
                "the old server exited after Ready without saying Released; taking over all the same"
            );
        }
        Ok(None) => {
            return Err("the old server closed the channel after Ready and still runs".to_owned());
        }
        Err(why) => return Err(why),
    }
    // The older server let go of everything and exits: a failure from here on is one after `Ready`.
    if cx.fail_at == Some(TakeoverStage::Released) {
        return Err(injected(TakeoverStage::Released));
    }
    report(IncomingEvent::Released);
    let bound = if let Some(listeners) = handed {
        Ok(listeners)
    } else {
        // Its listeners and locks are free once it has exited.
        if !exited_within(old.as_ref(), OLD_EXIT_WAIT) {
            tracing::warn!(wait = ?OLD_EXIT_WAIT, "the old server has not exited; binding all the same");
        }
        (cx.bind_own)()
    };
    // Only now, holding the server: until `Released` the older server's scripts serve its shells, and an upgrade that
    // aborts must leave them so. Before `Bound`, so before any shell of this server starts.
    let integration = match bound {
        Ok(_) => (cx.install_integration)(),
        Err(_) => None,
    };
    if bound.is_ok() {
        // Before an agent can call: they say which may.
        cx.agents
            .take_answers(LastSave::By(old_process), STORE_WAIT);
    }
    // The older server took messages for as long as it served, long after this one first read them.
    let mailbox = LastMessages::of(cx.loader.mailbox(STORE_WAIT), old_process);
    report(IncomingEvent::Bound {
        listeners: bound,
        integration,
        mailbox,
    });
    Ok(())
}

/// Why `msg`, which the older server said `when`, ends the takeover: the reason of its `Abort`, or that `msg` is out of
/// place.
fn unexpected(msg: &Takeover, when: &str) -> String {
    match msg {
        Takeover::Abort { reason } => format!("the old server ended the upgrade: {reason}"),
        other => format!("the old server said {} {when}", other.name()),
    }
}

/// Whether the older server's process exits within `wait`; `false` without a handle on it.
fn exited_within(old: Option<&ProcessHandle>, wait: Duration) -> bool {
    old.is_some_and(|p| p.wait_exit(wait).unwrap_or(false))
}

/// The state part, after `Welcome`.
struct StateIn {
    layout: Vec<u8>,
    screens: BTreeMap<TerminalId, Vec<u8>>,
    listeners: Listeners,
}

/// Reads the state part to its `StateDone`: the layout's chunks, each terminal's screen's chunks, the listeners and
/// locks. `Err` for anything out of turn, over its cap, or a closed channel.
fn receive_state(channel: &SeqStream, buf: &mut [u8]) -> Result<StateIn, String> {
    let (mut layout, mut layout_ended) = (Vec::new(), false);
    let (mut screens, mut ended) = (BTreeMap::<TerminalId, Vec<u8>>::new(), BTreeSet::new());
    let mut listeners = None;
    loop {
        let Some((msg, fds)) = recv(channel, buf)? else {
            return Err("the old server closed the channel during the state part".to_owned());
        };
        match msg {
            Takeover::Layout { chunk, last } if !layout_ended => {
                grow(&mut layout, &chunk, MAX_LAYOUT_BYTES, "the layout")?;
                layout_ended = last;
            }
            Takeover::Screen {
                terminal,
                chunk,
                last,
            } if !ended.contains(&terminal.0) => {
                let screen = screens.entry(TerminalId::from(terminal.0)).or_default();
                grow(screen, &chunk, MAX_SCREEN_BYTES, "a screen")?;
                if last {
                    ended.insert(terminal.0);
                }
            }
            Takeover::Listeners if listeners.is_none() => listeners = Some(listeners_from(fds)?),
            Takeover::StateDone if layout_ended && ended.len() == screens.len() => {
                let listeners = listeners.ok_or("the old server sent no listeners")?;
                return Ok(StateIn {
                    layout,
                    screens,
                    listeners,
                });
            }
            other => {
                return Err(unexpected(&other, "out of turn"));
            }
        }
    }
}

/// Appends `chunk` to `bytes`, unless that takes them past `cap`.
fn grow(bytes: &mut Vec<u8>, chunk: &[u8], cap: usize, what: &str) -> Result<(), String> {
    if bytes.len() + chunk.len() > cap {
        return Err(format!("{what} is over {cap} bytes"));
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}

/// The `Listeners` message's descriptors: the `server.sock` listener, the `hooks.sock` listener, `server.lock` and
/// `state.lock`.
fn listeners_from(fds: Vec<OwnedFd>) -> Result<Listeners, String> {
    let [server, hooks, server_lock, state_lock] = <[OwnedFd; 4]>::try_from(fds)
        .map_err(|fds| format!("Listeners carried {} descriptors, not 4", fds.len()))?;
    let listener =
        |fd, what| listener_from_fd(fd).map_err(|e| format!("the {what} handed over: {e}"));
    Ok(Listeners {
        server: listener(server, "server socket")?,
        hooks: Some(listener(hooks, "hook socket")?),
        locks: Some(ServerLocks {
            server: server_lock,
            state: state_lock,
        }),
    })
}

/// The older server's next message and its descriptors (as many as the message carries); `None` once it closed the
/// channel.
fn recv(channel: &SeqStream, buf: &mut [u8]) -> Result<Option<(Takeover, Vec<OwnedFd>)>, String> {
    let (n, fds) = match recv_with_fds(channel, buf, TAKEOVER_MAX_FDS) {
        // Closed with what this end sent unread: said once, ahead of what the older server sent before (an `Abort`,
        // say), so that and the end are read next.
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => {
            recv_with_fds(channel, buf, TAKEOVER_MAX_FDS)
        }
        got => got,
    }
    .map_err(|e| format!("could not read from the old server: {e}"))?;
    if n == 0 && fds.is_empty() {
        return Ok(None);
    }
    let msg: Takeover =
        decode(&buf[..n]).map_err(|e| format!("the old server sent what cannot be read: {e}"))?;
    if fds.len() != msg.fd_count() {
        return Err(format!(
            "the old server sent {} with {} descriptors, not {}",
            msg.name(),
            fds.len(),
            msg.fd_count()
        ));
    }
    Ok(Some((msg, fds)))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used)]

    use witty_platform::seq_pair;

    use super::*;

    /// A missing file is read as an empty mailbox: an older server that knows no messages, or never had any, leaves none.
    #[test]
    fn only_the_last_save_and_no_file_are_whole() {
        let old = AgentProcess {
            pid: 41,
            start_ticks: 7,
        };
        let by = |handed_over_by| SavedMailbox {
            last_message: 3,
            handed_over_by,
            ..SavedMailbox::default()
        };
        let of = |saved: &SavedMailbox, old| LastMessages::of(Ok(saved.clone()), old);
        let none = SavedMailbox::default();
        assert_eq!(of(&none, Some(old)), LastMessages::Whole(none.clone()));
        assert_eq!(of(&none, None), LastMessages::Whole(none.clone()));
        let last = by(Some(old));
        assert_eq!(of(&last, Some(old)), LastMessages::Whole(last.clone()));
        let later = AgentProcess {
            start_ticks: 8,
            ..old
        };
        for (saved, old) in [
            (by(None), Some(old)),
            (by(None), None),
            (last.clone(), None),
            (last, Some(later)),
        ] {
            assert_eq!(of(&saved, old), LastMessages::Older(saved.clone()));
        }
        let why = "no permission".to_owned();
        assert_eq!(
            LastMessages::of(Err(why.clone()), Some(old)),
            LastMessages::Unread(why)
        );
    }

    /// It says why and closes the channel at once, before or after it was sent `Hello`.
    #[test]
    fn the_reason_of_an_old_server_that_refuses_is_read() {
        for refused_first in [true, false] {
            let (old, new) = seq_pair().expect("pair");
            let refuse = || super::super::peer::say_abort(&old, "Git is still running");
            let (said, hello) = if refused_first {
                refuse();
                drop(old);
                (greet(&new, 1, &mut vec![0u8; TAKEOVER_MAX_PACKET]), None)
            } else {
                thread::scope(|s| {
                    let new = &new;
                    let greeting =
                        s.spawn(move || greet(new, 1, &mut vec![0u8; TAKEOVER_MAX_PACKET]));
                    let mut buf = vec![0u8; TAKEOVER_MAX_PACKET];
                    let hello = recv(&old, &mut buf).expect("read").expect("Hello").0;
                    refuse();
                    (greeting.join().expect("the thread"), Some(hello))
                })
            };
            let (said, _) = said.expect("an answer").expect("a message");
            assert_eq!(
                unexpected(&said, "in answer to Hello"),
                "the old server ended the upgrade: Git is still running"
            );
            assert_eq!(
                hello,
                (!refused_first).then_some(Takeover::Hello { proto: 1 })
            );
        }
        // An older build's server closes it without a word.
        let (old, new) = seq_pair().expect("pair");
        drop(old);
        let why =
            greet(&new, 1, &mut vec![0u8; TAKEOVER_MAX_PACKET]).expect_err("nothing was said");
        assert!(why.starts_with("could not send Hello"), "{why}");
    }

    /// An older server that exits with `Ready` unread resets the connection, ahead of the `Abort` it said: the `Abort`
    /// is read all the same, and then the end. Taken for the end, the reset would make a stop look like a lost
    /// `Released`.
    #[test]
    fn an_abort_is_read_behind_a_reset() {
        let (old, new) = seq_pair().expect("pair");
        send(&new, &Takeover::Ready { kept_layout: true }, &[]).expect("Ready");
        super::super::peer::say_abort(&old, "asked to stop");
        drop(old);
        let mut buf = vec![0u8; TAKEOVER_MAX_PACKET];
        let (said, _) = recv(&new, &mut buf).expect("read").expect("a message");
        let Takeover::Abort { reason } = said else {
            panic!("{said:?}");
        };
        assert_eq!(reason.as_str(), "asked to stop");
        assert!(recv(&new, &mut buf).expect("read").is_none(), "the end");
    }
}
