//! The keeper protocol: what a server or starter says to the per-user `witty-keeper` (ADR-0037), and what it says
//! back. One message per `SOCK_SEQPACKET` packet, encoded with postcard; file descriptors travel beside the packet
//! (`fd_count` says how many), never inside it.
//!
//! Variant order is part of the wire format (postcard encodes the variant index): new messages are only ever
//! appended, as the last variants of their enum. `Hello` and `Welcome` never change, since every keeper and server
//! build reads them first: `hello_and_welcome_are_frozen` pins their bytes, written by hand and never regenerated.
//!
//! Versions: each side says its [`KEEPER_PROTO`] (`Hello`, `Welcome`), and a connection speaks the lower of the two
//! ([`negotiate`]). A message appended later belongs to a later version (its `since`), and is sent only to a peer
//! that speaks it. A reader skips a packet it cannot decode (a newer peer's message, say) and goes on.

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::TerminalId;

/// The keeper protocol version, exchanged in `Hello` / `Welcome`.
pub const KEEPER_PROTO: u32 = 3;

/// The exit code of a server that handed itself over to a newer build's server (ADR-0037). The keeper reads it when it
/// reaps the server: its terminals are the other server's, not ones it meant to end, so any a failed upgrade gave back
/// to it are kept. Both builds of an upgrade share it, so it never changes (ADR-0055).
pub const SERVER_HANDED_OVER: i32 = 4;

/// The largest packet either side sends or accepts.
pub const KEEPER_MAX_PACKET: usize = 64 * 1024;

/// The most terminals one `Held` or `HeldMore` carries: a `HeldTerminal` encodes in at most 20 bytes, so this many fit
/// in a [`KEEPER_MAX_PACKET`] (the tests pin it at the largest values).
pub const HELD_PER_PACKET: usize = 2048;

/// The most bytes of environment a `StartServerEnv`'s memory file may hold, as [`encode_env`] writes it.
pub const KEEPER_MAX_ENV: usize = 16 << 20;

/// An environment as `(name, value)` OS bytes.
pub type Environment = Vec<(Vec<u8>, Vec<u8>)>;

/// The most descriptors any message carries (`Register` and `Orphan` carry 2): what a reader takes with a packet.
pub const KEEPER_MAX_FDS: usize = 2;

/// The version a connection speaks when the peer says `theirs` in its `Hello`: the lower of the two. `None` for
/// version 0, which no build speaks: the keeper answers it `Refused`.
#[must_use]
pub fn negotiate(theirs: u32) -> Option<u32> {
    (theirs >= 1).then(|| theirs.min(KEEPER_PROTO))
}

/// A keeper packet that cannot be encoded or decoded.
#[derive(Debug, thiserror::Error)]
pub enum KeeperError {
    /// The packet is over [`KEEPER_MAX_PACKET`].
    #[error("keeper packet of {len} bytes is over the {KEEPER_MAX_PACKET} byte cap")]
    TooLarge {
        /// The packet's length in bytes.
        len: usize,
    },
    /// The bytes are not one whole message (including trailing bytes after one).
    #[error("malformed keeper packet: {0}")]
    Malformed(String),
    /// An environment is over [`KEEPER_MAX_ENV`].
    #[error("keeper environment of {len} bytes is over the {KEEPER_MAX_ENV} byte cap")]
    EnvTooLarge {
        /// The environment's length in bytes.
        len: usize,
    },
}

/// Who is talking to the keeper.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role {
    /// A starter: asks the keeper to start a server.
    Starter,
    /// A server: registers its terminals.
    Server,
}

/// A message to the keeper. New messages are only ever appended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToKeeper {
    /// The first message: the protocol version and who is speaking.
    Hello {
        /// The sender's [`KEEPER_PROTO`].
        proto: u32,
        /// Who is speaking.
        role: Role,
    },
    /// Start a server (starter only). Paths, arguments and the environment are OS bytes.
    StartServer {
        /// The server executable.
        exe: Vec<u8>,
        /// Its arguments.
        args: Vec<Vec<u8>>,
        /// Its whole environment, as `(name, value)`: the starter's own, so the server (and the tray helper it
        /// starts) gets this session's bus and display, not those of whichever starter first started the keeper.
        env: Vec<(Vec<u8>, Vec<u8>)>,
        /// The path of its log file.
        log: Vec<u8>,
    },
    /// Hold a terminal; carries the PTY master and a pidfd (2 fds).
    Register {
        /// The terminal.
        terminal: TerminalId,
        /// The terminal's child process.
        pid: u32,
    },
    /// Stop holding a terminal.
    Close {
        /// The terminal.
        terminal: TerminalId,
    },
    /// Ask for the terminals whose server has gone.
    TakeOrphans,
    /// Ask which terminals the keeper holds, and their servers.
    List,
    /// A server says what it speaks, once after its `Hello`, when it knows: its
    /// [`TAKEOVER_PROTO`](crate::handoff::TAKEOVER_PROTO) and its build, so the keeper can match an upgrade to a
    /// server (version 2).
    ServerInfo {
        /// The server's `TAKEOVER_PROTO`; 0 when it cannot hand itself over (it lacks its hook socket, a lock or its
        /// layouts as bytes), so no window offers it an upgrade.
        takeover_proto: u32,
        /// The server's build text.
        build: String,
    },
    /// Hand the running server's terminals to the sender (a new server): the keeper answers `HandoffChannel`
    /// (1 fd) and gives the old server `HandoffRequested`, or `Busy` (version 2).
    TakeOver {
        /// The new client binary's path (OS bytes), which the old server puts in each `Relaunch`.
        client: Vec<u8>,
    },
    /// The upgrade's new server takes the terminals of server `from`, its old server (the pid `HandoffChannel`
    /// named): answered with `Orphan` items, then `OrphansDone`, none for any other pair (version 2).
    TakeTerminals {
        /// The pid of the server whose terminals to take.
        from: u32,
    },
    /// Ask which servers the keeper parents: answered with `Server` items, then `ServersDone` (version 2).
    ListServers,
    /// Retired: no build sends it, and a keeper ignores it. The slot stays so later variants keep their index
    /// (version 2).
    End {
        /// The pid of the server that registered it.
        server: u32,
        /// The terminal.
        terminal: TerminalId,
    },
    /// The new server reports the upgrade's end: whether it took over, and a line saying so (version 2).
    TakeOverResult {
        /// Whether the takeover succeeded.
        ok: bool,
        /// What happened, for the user.
        text: String,
    },
    /// Start a server (starter only), with its environment in a file: the one descriptor beside the packet is a
    /// memory file holding [`encode_env`]'s bytes, so an environment of any size to [`KEEPER_MAX_ENV`] starts
    /// (version 3).
    StartServerEnv {
        /// The server executable.
        exe: Vec<u8>,
        /// Its arguments.
        args: Vec<Vec<u8>>,
        /// The path of its log file.
        log: Vec<u8>,
    },
}

/// One terminal the keeper holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldTerminal {
    /// The terminal.
    pub terminal: TerminalId,
    /// The pid of the server it was registered by.
    pub server: u32,
    /// The terminal's child process.
    pub pid: u32,
}

/// A message from the keeper. New messages are only ever appended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FromKeeper {
    /// The keeper accepts the `Hello`.
    Welcome {
        /// The keeper's [`KEEPER_PROTO`].
        proto: u32,
    },
    /// The keeper cannot talk this protocol.
    Refused {
        /// The keeper's [`KEEPER_PROTO`].
        keeper_proto: u32,
    },
    /// The server started.
    Started {
        /// The server's pid.
        pid: u32,
    },
    /// The server did not start.
    StartFailed {
        /// Why.
        text: String,
    },
    /// The server the keeper started has exited.
    ServerExited {
        /// Its exit code, if it had one.
        code: Option<i32>,
    },
    /// A held terminal's child exited.
    Exited {
        /// The terminal.
        terminal: TerminalId,
        /// Its exit code, if it had one.
        code: Option<i32>,
    },
    /// An orphaned terminal; carries the PTY master and a pidfd (2 fds).
    Orphan {
        /// The terminal.
        terminal: TerminalId,
        /// The terminal's child process.
        pid: u32,
    },
    /// No more orphans follow.
    OrphansDone,
    /// The terminals the keeper holds, answering `List`.
    Held {
        /// Every held terminal.
        terminals: Vec<HeldTerminal>,
    },
    /// An upgrade was asked for: the old server is to hand its terminals over; carries one end of the handoff
    /// socketpair (1 fd) (version 2).
    HandoffRequested {
        /// The new client binary's path (OS bytes), from `TakeOver`.
        client: Vec<u8>,
    },
    /// The new server's end of the handoff socketpair (1 fd), answering `TakeOver` (version 2).
    HandoffChannel {
        /// The pid of the server it takes over from, which the new server names in `TakeTerminals`.
        old: u32,
    },
    /// One server the keeper parents, answering `ListServers` (version 2).
    Server {
        /// The server's pid.
        pid: u32,
        /// The server's `TAKEOVER_PROTO`.
        takeover_proto: u32,
        /// The server's build text.
        build: String,
    },
    /// No more servers follow (version 2).
    ServersDone,
    /// The upgrade is over, answering `TakeOverResult` to the one that asked for it (version 2).
    TakeOverDone {
        /// Whether the takeover succeeded.
        ok: bool,
        /// What happened, for the user.
        text: String,
    },
    /// An upgrade is already running (version 2).
    Busy,
    /// A terminal that exited while no server owned it: its exit, kept for the next server and sent with the
    /// orphans, before `OrphansDone` (version 3).
    Ended {
        /// The terminal.
        terminal: TerminalId,
        /// Its exit code, if it had one.
        code: Option<i32>,
    },
    /// Some of the terminals the keeper holds, answering `List`: more follow, and the answer ends with a `Held`
    /// (version 3).
    HeldMore {
        /// This part of the terminals.
        terminals: Vec<HeldTerminal>,
    },
}

impl ToKeeper {
    /// The message's name, for logs: its variant alone, never its fields (`StartServer` carries the starter's
    /// whole environment, API keys included).
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "Hello",
            Self::StartServer { .. } => "StartServer",
            Self::Register { .. } => "Register",
            Self::Close { .. } => "Close",
            Self::TakeOrphans => "TakeOrphans",
            Self::List => "List",
            Self::ServerInfo { .. } => "ServerInfo",
            Self::TakeOver { .. } => "TakeOver",
            Self::TakeTerminals { .. } => "TakeTerminals",
            Self::ListServers => "ListServers",
            Self::End { .. } => "End",
            Self::TakeOverResult { .. } => "TakeOverResult",
            Self::StartServerEnv { .. } => "StartServerEnv",
        }
    }

    /// The protocol version this message first appeared in: it is sent only on a connection that speaks it or
    /// a later one.
    #[must_use]
    pub fn since(&self) -> u32 {
        match self {
            Self::Hello { .. }
            | Self::StartServer { .. }
            | Self::Register { .. }
            | Self::Close { .. }
            | Self::TakeOrphans
            | Self::List => 1,
            Self::ServerInfo { .. }
            | Self::TakeOver { .. }
            | Self::TakeTerminals { .. }
            | Self::ListServers
            | Self::End { .. }
            | Self::TakeOverResult { .. } => 2,
            Self::StartServerEnv { .. } => 3,
        }
    }

    /// How many file descriptors travel beside this message.
    #[must_use]
    pub fn fd_count(&self) -> usize {
        match self {
            Self::Register { .. } => 2,
            Self::Hello { .. }
            | Self::StartServer { .. }
            | Self::Close { .. }
            | Self::TakeOrphans
            | Self::List
            | Self::ServerInfo { .. }
            | Self::TakeOver { .. }
            | Self::TakeTerminals { .. }
            | Self::ListServers
            | Self::End { .. }
            | Self::TakeOverResult { .. } => 0,
            Self::StartServerEnv { .. } => 1,
        }
    }
}

impl FromKeeper {
    /// The message's name, for logs: its variant alone, never its fields.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Welcome { .. } => "Welcome",
            Self::Refused { .. } => "Refused",
            Self::Started { .. } => "Started",
            Self::StartFailed { .. } => "StartFailed",
            Self::ServerExited { .. } => "ServerExited",
            Self::Exited { .. } => "Exited",
            Self::Orphan { .. } => "Orphan",
            Self::OrphansDone => "OrphansDone",
            Self::Held { .. } => "Held",
            Self::HandoffRequested { .. } => "HandoffRequested",
            Self::HandoffChannel { .. } => "HandoffChannel",
            Self::Server { .. } => "Server",
            Self::ServersDone => "ServersDone",
            Self::TakeOverDone { .. } => "TakeOverDone",
            Self::Busy => "Busy",
            Self::Ended { .. } => "Ended",
            Self::HeldMore { .. } => "HeldMore",
        }
    }

    /// The protocol version this message first appeared in: it is sent only on a connection that speaks it or
    /// a later one.
    #[must_use]
    pub fn since(&self) -> u32 {
        match self {
            Self::Welcome { .. }
            | Self::Refused { .. }
            | Self::Started { .. }
            | Self::StartFailed { .. }
            | Self::ServerExited { .. }
            | Self::Exited { .. }
            | Self::Orphan { .. }
            | Self::OrphansDone
            | Self::Held { .. } => 1,
            Self::HandoffRequested { .. }
            | Self::HandoffChannel { .. }
            | Self::Server { .. }
            | Self::ServersDone
            | Self::TakeOverDone { .. }
            | Self::Busy => 2,
            Self::Ended { .. } | Self::HeldMore { .. } => 3,
        }
    }

    /// How many file descriptors travel beside this message.
    #[must_use]
    pub fn fd_count(&self) -> usize {
        match self {
            Self::Orphan { .. } => 2,
            Self::HandoffRequested { .. } | Self::HandoffChannel { .. } => 1,
            Self::Welcome { .. }
            | Self::Refused { .. }
            | Self::Started { .. }
            | Self::StartFailed { .. }
            | Self::ServerExited { .. }
            | Self::Exited { .. }
            | Self::OrphansDone
            | Self::Held { .. }
            | Self::Server { .. }
            | Self::ServersDone
            | Self::TakeOverDone { .. }
            | Self::Busy
            | Self::Ended { .. }
            | Self::HeldMore { .. } => 0,
        }
    }
}

/// Encodes one message as one packet.
///
/// # Errors
/// [`KeeperError::TooLarge`] if the packet would be over [`KEEPER_MAX_PACKET`]; [`KeeperError::Malformed`] if
/// postcard cannot serialize it.
pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>, KeeperError> {
    let bytes = postcard::to_allocvec(msg).map_err(|e| KeeperError::Malformed(e.to_string()))?;
    if bytes.len() > KEEPER_MAX_PACKET {
        return Err(KeeperError::TooLarge { len: bytes.len() });
    }
    Ok(bytes)
}

/// Decodes one packet as one message.
///
/// # Errors
/// [`KeeperError::TooLarge`] for a packet over [`KEEPER_MAX_PACKET`] (refused before parsing);
/// [`KeeperError::Malformed`] if the bytes are not exactly one message.
pub fn decode<T: DeserializeOwned>(packet: &[u8]) -> Result<T, KeeperError> {
    if packet.len() > KEEPER_MAX_PACKET {
        return Err(KeeperError::TooLarge { len: packet.len() });
    }
    let (msg, rest) =
        postcard::take_from_bytes(packet).map_err(|e| KeeperError::Malformed(e.to_string()))?;
    if !rest.is_empty() {
        return Err(KeeperError::Malformed(format!(
            "{} trailing bytes",
            rest.len()
        )));
    }
    Ok(msg)
}

/// Encodes an environment, as `(name, value)` OS bytes, for the memory file of a `StartServerEnv`.
///
/// # Errors
/// [`KeeperError::EnvTooLarge`] if it is over [`KEEPER_MAX_ENV`]; [`KeeperError::Malformed`] if postcard cannot
/// serialize it.
pub fn encode_env(env: &[(Vec<u8>, Vec<u8>)]) -> Result<Vec<u8>, KeeperError> {
    let bytes = postcard::to_allocvec(env).map_err(|e| KeeperError::Malformed(e.to_string()))?;
    if bytes.len() > KEEPER_MAX_ENV {
        return Err(KeeperError::EnvTooLarge { len: bytes.len() });
    }
    Ok(bytes)
}

/// Decodes the bytes [`encode_env`] wrote.
///
/// # Errors
/// [`KeeperError::EnvTooLarge`] for bytes over [`KEEPER_MAX_ENV`] (refused before parsing);
/// [`KeeperError::Malformed`] if they are not exactly one environment.
pub fn decode_env(bytes: &[u8]) -> Result<Environment, KeeperError> {
    if bytes.len() > KEEPER_MAX_ENV {
        return Err(KeeperError::EnvTooLarge { len: bytes.len() });
    }
    let (env, rest) =
        postcard::take_from_bytes(bytes).map_err(|e| KeeperError::Malformed(e.to_string()))?;
    if !rest.is_empty() {
        return Err(KeeperError::Malformed(format!(
            "{} trailing bytes",
            rest.len()
        )));
    }
    Ok(env)
}
