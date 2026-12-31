//! How agents of one kind take part in messages between agents (ADR-0022), and what turning them on changes in the
//! agent's own configuration.

use super::{AgentSessionId, CallerId, ForegroundProcess, GlobalIntegration, IntegrationError};

/// The name under which an agent knows Witty's MCP server.
pub const MCP_SERVER_NAME: &str = "witty";

/// What turning messages on for one kind of agent changes in the agent's configuration. The user is shown the commands
/// and the text as they are, and nothing else is done.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessagingSetup {
    /// The agent's own commands for its entry of Witty's MCP server.
    pub commands: SetupCommands,
    /// The entry that they add.
    pub entry: ServerEntry,
    /// The change to the agent's settings file, if there is one. [`AgentMessaging::settings`] makes it.
    pub settings: Option<GlobalIntegration>,
    /// What follows once all of it is done.
    pub after: AfterSetup,
}

/// Witty's MCP server as an agent's configuration names it. An answer of the user's stands only while this is what would
/// be set up.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerEntry {
    /// The command that runs it, program first.
    pub command: Vec<String>,
    /// The runtime folder it is told, if it has to be.
    pub runtime_dir: Option<String>,
}

/// The commands for the entry [`MCP_SERVER_NAME`], each program first: a path, or a name to look up on `PATH`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetupCommands {
    /// Adds it.
    pub add: Vec<String>,
    /// Prints it, or says that there is none. [`AgentMessaging::setup_entry`] reads the answer.
    pub check: Vec<String>,
    /// Removes it.
    pub remove: Vec<String>,
}

/// What a kind of agent needs after its configuration changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterSetup {
    /// Nothing: a session reads it as it starts.
    Nothing,
    /// The shared Codex server is told to read its MCP servers again, which reaches the sessions it runs.
    ReloadCodex,
}

/// What a command printed, and the code it ended with.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOutput {
    /// 0 if it succeeded.
    pub code: i32,
    /// Its standard output.
    pub stdout: String,
    /// Its standard error.
    pub stderr: String,
}

/// What [`SetupCommands::check`] says about the entry. Witty's own runs a `witty-server` as this adapter's MCP server.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetupEntry {
    /// The agent said in so many words that there is none. A check that failed in any other way is
    /// [`Unclear`](Self::Unclear).
    Absent,
    /// The one [`SetupCommands::add`] makes.
    Current,
    /// Witty's own from another time: another path, or another environment.
    Stale,
    /// Witty's own, and the user switched it off in the agent.
    SwitchedOff,
    /// Another's. It is never changed.
    Other,
    /// One of another scope, which hides the one that the commands change.
    Hidden,
    /// Nothing that can be told: the check failed, or its answer cannot be read.
    Unclear,
}

/// How agents of one kind are told that a message waits, and how they are set up for messages. Called on the agent host
/// thread and on the threads that run its commands; implementations must not block, do I/O, or panic on any input. The
/// answers of [`caller`](Self::caller) and [`waits`](Self::waits) never change.
pub trait AgentMessaging {
    /// How one that calls is told apart from the others.
    fn caller(&self) -> CallerId;
    /// Whether an agent keeps a waiter of its own, which takes the notice. Otherwise the host wakes it, with
    /// [`wake`](Self::wake).
    fn waits(&self) -> bool;
    /// The command that gives `session` the text `notice`, program first: a path, or a name to look up on `PATH`.
    /// `process` is the agent's process, if it is known. `None` for a session id that is not safe on a command line, and
    /// for an adapter that waits.
    ///
    /// `notice` is one whole argument, and nothing else in the command comes from the agent but its program and its
    /// session: the text can appear where the user's own prompts do.
    fn wake(
        &self,
        session: &AgentSessionId,
        process: Option<&ForegroundProcess>,
        notice: &str,
    ) -> Option<Vec<String>>;
    /// What turning messages on changes. `process` is an agent of this kind that runs, if one does: only the program to
    /// run may come from it. `None` if they cannot be turned on now.
    fn setup(&self, process: Option<&ForegroundProcess>) -> Option<MessagingSetup>;
    /// What [`SetupCommands::check`] said with `output`, whether it failed or not. Only words that are known to say that
    /// there is no entry are [`SetupEntry::Absent`]: an entry that is overlooked could be written over.
    fn setup_entry(&self, output: &CommandOutput) -> SetupEntry;
    /// Makes the change that [`MessagingSetup::settings`] describes. `None` for an adapter without one.
    fn settings(&self) -> Option<&dyn MessagingSettings> {
        None
    }
    /// Whether [`AfterSetup`] reaches a session that runs in `process`, so that it need not start again.
    fn takes_reload(&self, process: &ForegroundProcess) -> bool {
        let _ = process;
        false
    }
    /// What the user types to start the agent again, with `session` if that is known and safe on a command line.
    fn restart(&self, session: Option<&AgentSessionId>) -> Vec<String>;
}

/// The part of turning messages on and off that is in the agent's settings file. The host reads and writes the file, and
/// `current` is what it holds (`None` if it is absent). Every method leaves alone what is not Witty's: the user's own
/// entries, and the entries of [`AgentIntegration`](super::AgentIntegration), which the user answers separately.
pub trait MessagingSettings {
    /// The file's new contents with everything that messages need.
    ///
    /// # Errors
    /// [`IntegrationError`] when `current` cannot be safely extended.
    fn add(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError>;
    /// Whether `current` has all of it, as [`add`](Self::add) would write it.
    fn is_added(&self, current: Option<&[u8]>) -> bool;
    /// The permission rules in `current` that [`add`](Self::add) would add and that are there already. `known` are those
    /// found the last time messages were turned on: while Witty's other entries are in the file, a rule that is not
    /// among them is Witty's.
    fn users_rules(&self, current: Option<&[u8]>, known: &[String]) -> Vec<String>;
    /// The file's new contents without what [`add`](Self::add) adds, from this build or an older one. The rules `keep`
    /// stay.
    ///
    /// # Errors
    /// [`IntegrationError`] when `current` cannot be read.
    fn remove(&self, current: &[u8], keep: &[String]) -> Result<Vec<u8>, IntegrationError>;
}
