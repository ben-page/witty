//! What the server sends the agent host, and the host as the server sees it. The host's answers are
//! [`AgentEvent`](witty_core::AgentEvent)s through an [`AgentSink`](witty_core::AgentSink).

use std::os::fd::OwnedFd;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::Receiver;
use witty_core::messaging::AgentProcess;
use witty_core::{AdapterId, AgentSessionId, ConsentChoiceCore, LaunchPlan, LaunchRequest};
use witty_core::{TerminalId, WakeId, WindowId};
use witty_platform::Listener;

use crate::control::ControlSink;

/// A fact or request the server sends the agent host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentCmd {
    /// A terminal started.
    TerminalStarted {
        /// The terminal.
        terminal: TerminalId,
        /// Its working folder.
        cwd: Option<String>,
        /// The adapter its profile named.
        profile_adapter: Option<AdapterId>,
    },
    /// The terminal's foreground process changed.
    Foreground {
        /// The terminal.
        terminal: TerminalId,
        /// The foreground process group's leader.
        pid: Option<u32>,
        /// Whether that is the terminal's shell (no program to look for an agent in).
        shell: bool,
    },
    /// An OSC 7501 status record named its `app` (empty: no app any more).
    StatusApp {
        /// The terminal.
        terminal: TerminalId,
        /// The app.
        app: String,
    },
    /// A detected agent's terminal title, sampled at the status poll.
    TerminalTitle {
        /// The terminal.
        terminal: TerminalId,
        /// The program's title, independent of any custom tab name.
        title: String,
    },
    /// The terminal ended.
    TerminalEnded {
        /// The terminal.
        terminal: TerminalId,
    },
    /// The user answered a consent dialog.
    Consent {
        /// The adapter asked about.
        adapter: AdapterId,
        /// The answer.
        choice: ConsentChoiceCore,
    },
    /// The server dropped the adapter's consent question unanswered: its terminal exited before
    /// any window could answer it. A question still pending (asked in this run, not answered)
    /// counts as not asked, so the next detection by process asks again; an answered one (Not
    /// now, Never, Add) and one never asked are untouched.
    ConsentDropped {
        /// The adapter asked about.
        adapter: AdapterId,
    },
    /// The user wants messages between agents for one kind. That changes the agent's configuration, so the host asks
    /// first ([`AgentEvent::MessagesConsentNeeded`](witty_core::AgentEvent::MessagesConsentNeeded)).
    AskMessages {
        /// The kind's adapter.
        adapter: AdapterId,
        /// Where they want to be asked.
        window: WindowId,
    },
    /// The user answered a question about messages.
    MessagesConsent {
        /// The adapter asked about.
        adapter: AdapterId,
        /// Which question. Add allows only what that one showed, and nothing if another took its place.
        question: u64,
        /// The answer.
        choice: ConsentChoiceCore,
    },
    /// No window could show a question about messages, or the one that did is gone: it counts as not asked.
    MessagesConsentDropped {
        /// The adapter asked about.
        adapter: AdapterId,
        /// Which question.
        question: u64,
    },
    /// A window shows these terminals now, and an earlier question about messages found none
    /// ([`MessagesConsentDropped`](Self::MessagesConsentDropped)): asks in one of them, if there is still something to
    /// ask.
    OfferMessages {
        /// The terminals.
        shown: Vec<TerminalId>,
    },
    /// The user turned messages between agents off for one kind. They are off at once and stay so, and what turning them
    /// on added to the agent's configuration is removed. The host says what they are after it
    /// ([`AgentEvent::Messaging`](witty_core::AgentEvent::Messaging)).
    TurnMessagesOff {
        /// The kind's adapter.
        adapter: AdapterId,
    },
    /// Messages wait for the terminal's agent: tell it. Sent once however many wait, and only for an agent that has no
    /// waiter of its own ([`AgentEvent::Messaging`](witty_core::AgentEvent::Messaging)).
    Wake {
        /// The terminal.
        terminal: TerminalId,
        /// The agent's session.
        session: AgentSessionId,
        /// Which wake this is: what comes of it names it. One that was sent later is greater.
        wake: WakeId,
    },
}

/// Whose last save the user's stored answers about messages are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastSave {
    /// Any server's that ended: they are all there is.
    Any,
    /// They have to be the ones that this process saved as it handed over (ADR-0037). If they are not, a "no" can be
    /// missing, so no "yes" counts. `None` if the process is not known.
    By(Option<AgentProcess>),
}

/// The agent host as the server sees it.
pub trait AgentService: Send + Sync {
    /// Queues a command for the host thread. Never blocks.
    fn send(&self, cmd: AgentCmd);
    /// Fixed words before this profile command. Pure and fast on the router thread.
    fn launch_prefix(&self, _adapter: &AdapterId, _argv: &[String]) -> &'static [&'static str] {
        &[]
    }
    /// The named adapter's launch plan, if any; `None` too when the adapter panics. Pure and fast:
    /// callable on the router thread.
    fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan>;
    /// The named adapter's command that resumes `session`, if it has one. Pure and fast: callable on the router
    /// thread. The default knows none.
    fn resume_command(&self, adapter: &AdapterId, session: &AgentSessionId) -> Option<Vec<String>> {
        let _ = (adapter, session);
        None
    }
    /// What the user types to start an agent of the named adapter again, with `session` if that is known. `None` for an
    /// adapter whose agents exchange no messages: nothing else needs it. Pure and fast: callable on the router thread.
    /// The default knows none.
    fn restart_command(
        &self,
        adapter: &AdapterId,
        session: Option<&AgentSessionId>,
    ) -> Option<Vec<String>> {
        let _ = (adapter, session);
        None
    }
    /// A copy of the hook socket's listening descriptor, for an upgrade to hand to the new server (ADR-0037).
    /// `None` without a hook socket, once it was released, or when the copy failed (logged). The default has none.
    /// Callable on the router thread: it only copies a descriptor.
    fn copy_hook_listener(&self) -> Option<OwnedFd> {
        None
    }
    /// The upgrade is done: stops taking hook connections, keeping the socket file for the new server, which
    /// listens on the same socket, and returns this process's descriptor of it to close. Waits for the hook accept
    /// thread to end, which it does as soon as it is woken. `None` without a hook socket, or when the thread could
    /// not be woken (logged; the socket is then kept open until the process exits). The default has none.
    fn release_hooks(&self) -> Option<OwnedFd> {
        None
    }
    /// Takes hook connections on `listener` from now on: a hook socket an upgrade's new server took over, or bound
    /// once the old server let go of its own (ADR-0037), for a host started without one. `false` (`listener`
    /// dropped, logged) when it already has a hook socket or its accept thread cannot start. The default takes
    /// none. Callable on the router thread: it starts a thread.
    fn listen_hooks(&self, listener: Listener) -> bool {
        drop(listener);
        false
    }
    /// Serves the socket for the agents' calls at `path` from now on (ADR-0022): every call reaches `sink`. `false`
    /// (logged) when it already serves one, or the socket cannot be bound. The default serves none. Callable on the
    /// router thread: it binds a socket and starts a thread.
    fn listen_control(&self, path: &Path, sink: Arc<dyn ControlSink>) -> bool {
        let _ = (path, sink);
        false
    }
    /// Stops serving the agents' calls and removes the socket file, for an upgrade: every connection closes, and the
    /// new server can bind the path once this returns. Does nothing without such a socket. The default has none.
    ///
    /// Can wait more than a second for peers that do not read, so never call it on the router thread.
    fn release_control(&self) {}
    /// An upgrade begins (ADR-0037): no agent's configuration is changed for messages from now on, until
    /// [`go_on_with_setups`](Self::go_on_with_setups). `false`, with nothing held, if one is being changed right now:
    /// this process has to finish that. The default changes none. Callable on the router thread.
    fn hold_setups(&self) -> bool {
        true
    }
    /// The upgrade did not happen: agents' configurations may be changed again, and what was held up goes on. Does
    /// nothing if nothing is held.
    fn go_on_with_setups(&self) {}
    /// The upgrade is done: saves the user's answers about messages for the new server, after all commands sent before,
    /// as the last save of this process, `own`, and never again. The receiver gets whether that worked; `None` without
    /// such answers. Callable on the router thread.
    fn leave_answers(&self, own: Option<AgentProcess>) -> Option<Receiver<bool>> {
        let _ = own;
        None
    }
    /// Reads the user's answers about messages, for a host started with
    /// [`consent_later`](crate::HostMessaging::consent_later): no other server uses them any more. `last` says whose
    /// last save they have to be. The sink knows which agents can exchange messages once this returns, which it does
    /// within `wait`. Can wait for the disk, so never call it on the router thread.
    fn take_answers(&self, last: LastSave, wait: Duration) {
        let _ = (last, wait);
    }
}
