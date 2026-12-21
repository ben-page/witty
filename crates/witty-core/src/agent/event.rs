//! What the agent host tells the server: the events an [`AgentSink`](crate::AgentSink) takes.

use super::{ActivityEvent, AdapterId, AgentSessionId, GlobalIntegration};
use crate::ids::TerminalId;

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
    },
    /// A message for the user (a failed settings write).
    Notice(String),
}
