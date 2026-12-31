//! What the agent host tells the server: the events an [`AgentSink`](crate::AgentSink) takes.

use super::{ActivityEvent, AdapterId, AgentSessionId, GlobalIntegration};
use crate::ids::{TerminalId, WakeId, WindowId};
use crate::messaging::AgentProcess;

/// How an agent that sends or reads messages is told apart from the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallerId {
    /// By the terminal its environment names, checked against the terminal's agent process.
    Terminal,
    /// By the agent session its call names. Its environment is never used: one process can serve many terminals.
    Session,
}

/// Where a question about messages is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedIn {
    /// In the window where the user asked for messages.
    Window(WindowId),
    /// In the window that shows this terminal: nobody asked for it.
    Terminal(TerminalId),
}

/// Why the user is asked about messages again, though they said yes to them: that yes does not count any more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskedAgain {
    /// What Witty set up is not what it would set up now.
    Changed,
    /// They may have turned messages off since, in a server that could not save that.
    MaybeOff,
    /// It stopped counting in an earlier run, or could not be read at the start.
    Earlier,
}

/// What Witty is doing to the configuration of one kind of agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessagingChange {
    /// It sets up what messages need. They are not on yet.
    TurningOn,
    /// It removes what it had set up. They are off already.
    TurningOff,
}

/// What the agent host tells the server, through an [`AgentSink`](crate::AgentSink).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentEvent {
    /// An adapter claimed the terminal.
    Detected {
        /// The terminal.
        terminal: TerminalId,
        /// The adapter.
        adapter: AdapterId,
        /// The adapter's name for the user.
        name: String,
        /// The adapter's optional icon.
        icon: Option<super::AgentIcon>,
    },
    /// No adapter claims the terminal any more.
    Ended {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Whether an agent runs behind the terminal's shell: started with `&`, or stopped with Ctrl+Z. Sent on a change
    /// only; none until the first.
    Background {
        /// The terminal.
        terminal: TerminalId,
        /// Whether one runs.
        running: bool,
    },
    /// The process of the terminal's agent. Sent before the session it runs is, after each
    /// [`Detected`](Self::Detected) if it is known, and on each change. An agent stopped with Ctrl+Z keeps its process,
    /// though [`Ended`](Self::Ended) is sent for it.
    Process {
        /// The terminal.
        terminal: TerminalId,
        /// The process; `None` once it is gone, or another program's agent is in its place.
        process: Option<AgentProcess>,
    },
    /// Whether the terminal's agent has to start again before it can use messages: it started before they were turned
    /// on. Sent after [`Process`](Self::Process), when it is so and when it changes.
    NeedsRestart {
        /// The terminal.
        terminal: TerminalId,
        /// Whether it has to.
        needed: bool,
    },
    /// The agent's name for the terminal.
    Title {
        /// The terminal.
        terminal: TerminalId,
        /// The title.
        title: String,
    },
    /// The agent's session id.
    Session {
        /// The terminal.
        terminal: TerminalId,
        /// The agent session.
        session: AgentSessionId,
    },
    /// The monitor lost the association with its session.
    SessionCleared {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Whether the agent's session has a conversation, which it can resume
    /// ([`AgentOutput::Conversation`](super::AgentOutput::Conversation)).
    Conversation {
        /// The terminal.
        terminal: TerminalId,
        /// The session.
        session: AgentSessionId,
        /// Whether it has one.
        exists: bool,
    },
    /// Whether the agent itself says that it does nothing ([`AgentOutput::Idle`](super::AgentOutput::Idle)).
    Idle {
        /// The terminal.
        terminal: TerminalId,
        /// Whether it does nothing.
        idle: bool,
    },
    /// Commands the agent ran: what one step of the host learned for the terminal, in order
    /// (a long transcript replayed at once is one event, not one per command).
    Activity {
        /// The terminal.
        terminal: TerminalId,
        /// The events, oldest first.
        events: Vec<ActivityEvent>,
    },
    /// The terminal's activity log starts over.
    ActivityReset {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Ask the user whether to add an adapter's global integration.
    ConsentNeeded {
        /// The terminal the agent was detected in.
        terminal: TerminalId,
        /// The adapter.
        adapter: AdapterId,
        /// The agent's name for the user.
        agent_name: String,
        /// The exact file and text the dialog shows.
        integration: GlobalIntegration,
        /// Whether its file is there already.
        file_exists: bool,
    },
    /// Ask the user whether to turn on messages for one kind of agent. It takes the place of an earlier question about
    /// the same kind, also of one about its global integration.
    MessagesConsentNeeded {
        /// Where.
        ask: AskedIn,
        /// The kind's adapter.
        adapter: AdapterId,
        /// The agent's name for the user.
        agent_name: String,
        /// Why they are asked again; `None` for the first time, and after a no.
        again: Option<AskedAgain>,
        /// Which question this is. The answer names it, so that it allows nothing but what was shown.
        question: u64,
        /// The exact command that would run.
        command: String,
        /// The exact file and text, if a settings file changes too.
        settings: Option<GlobalIntegration>,
        /// Whether that file is there already.
        file_exists: bool,
    },
    /// Whether agents of one kind exchange messages, and how. Sent at start for each kind that can, and on each change;
    /// a kind it was never sent for cannot.
    Messaging {
        /// The kind's adapter.
        adapter: AdapterId,
        /// The agent's name for the user.
        name: String,
        /// Whether messages are on for it.
        on: bool,
        /// What is being done about that.
        change: Option<MessagingChange>,
        /// How one that calls is identified.
        caller: CallerId,
        /// Whether a waiter of its own takes the notice, so that the server gives it. Otherwise the host wakes it.
        waits: bool,
    },
    /// The program of the terminal's agent took the notice of a message. That says neither that the agent woke nor that
    /// it read anything.
    NoticeTaken {
        /// The terminal.
        terminal: TerminalId,
        /// The session the notice was for.
        session: AgentSessionId,
        /// The latest wake this settles, with every earlier one for the session that nothing was said of yet.
        wake: WakeId,
    },
    /// The host could not wake the terminal's agent for a message.
    WakeFailed {
        /// The terminal.
        terminal: TerminalId,
        /// The session that was to be woken. The terminal can have another agent by now.
        session: AgentSessionId,
        /// The latest wake that failed, as in [`NoticeTaken`](Self::NoticeTaken).
        wake: WakeId,
        /// The reason.
        why: String,
    },
    /// A message for the user (a failed settings write).
    Notice(String),
}
