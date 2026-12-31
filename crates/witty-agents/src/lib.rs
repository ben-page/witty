//! Agent adapters for Witty (ADR-0019), the generic OSC 7501, Claude Code, Codex and Antigravity
//! adapters, and the agent host that runs them.
//!
//! Adapters are pure logic. They never touch the filesystem: a monitor asks the agent host for
//! reads, finds and watches with [`AgentOutput`](witty_core::AgentOutput) messages and gets the
//! answers back as [`AgentInput`](witty_core::AgentInput)s. The [`AgentHost`] is the one
//! thread that does that I/O, takes hook events from the hook socket, and writes an adapter's
//! global integration after the user's consent. The server sees it as an [`AgentService`] and
//! hears from it through an [`AgentSink`](witty_core::AgentSink). It also has an agent told that messages wait for it,
//! with the agent's own command ([`AgentCmd::Wake`]), run by a [`CommandRunner`]. This crate depends on `witty-core` and
//! `witty-platform` only, never on the server, protocol or UI.
//!
//! Beside the hook socket, the [`ControlListener`] serves the socket through which agents message each other
//! (ADR-0022); it hands each request to a [`ControlSink`]. [`ControlClient`] is an MCP server's end of it.
//!
//! # Host contract
//!
//! - `Read` of a file answers `FileRead` with its bytes; a file larger than the read's `max_bytes`
//!   or than 64 MiB answers `FileMissing`. A missing or unreadable path, a symlink, a folder and
//!   anything but a regular file answer `FileMissing`: folders are never listed, and reads never
//!   follow a symlink in the last component nor wait on a FIFO (the path is opened once,
//!   `O_NOFOLLOW | O_NONBLOCK`, and checked by `fstat`).
//! - `Find` answers `Found` with the regular files named `file_name` in the folders directly
//!   inside `root`, as `<root>/<folder>/<file_name>` on the normalised root, sorted by folder.
//!   At most 16,384 of `root`'s entries are read and 8 files named; a cut is logged at `debug`.
//!   `root` is opened once without following a symlink in its last component or waiting on a
//!   FIFO and must be a folder; each folder is opened without following a symlink, and a
//!   symlinked file, a FIFO or a folder named `file_name` is never found. A `root` that cannot
//!   be searched, or a `file_name` that is not one component, finds nothing. `root` and
//!   `file_name` are echoed as asked. `complete` is false when such a file can be there all the
//!   same: after an error, a cap or a refusal, or with a folder that could not be looked into.
//! - `FindNested` answers `FoundNested` with regular files ending in `suffix` exactly `depth`
//!   folders below `root`. At every level the host visits child folders in descending name
//!   order (newest dates first) and returns paths on the normalised root in discovery order.
//!   It stops at 16,384 entries across the tree (including nonmatches) or 8 paths. It follows
//!   no symlink, including in the root. An unreadable or relative root, a depth outside
//!   `1..=4`, or a suffix empty or containing `/` or NUL finds nothing. The answer echoes
//!   `root`, `depth` and `suffix` as asked.
//! - Reads, watches and finds are confined to the adapter's `file_roots` (read and normalised
//!   once at registration, compared lexically by component): outside them a `Read` answers
//!   `FileMissing`, a `Watch` is not started and neither kind of find returns paths.
//! - `Watch` of a file that does not exist yet keeps watching: the host delivers its bytes once it
//!   appears (Claude Code writes a new session's transcript only after the first message).
//!   Watched files are opened without following a symlink and checked every poll interval
//!   ([`AgentHostConfig`], 250 ms by default): growth arrives as `FileAppended` (new bytes
//!   only), a shrink or a replacement as `FileReset` followed by the bytes from the start.
//! - Agent text is cut before the sink: a title to [`MAX_TITLE_CHARS`], command text to
//!   [`MAX_COMMAND_TEXT_CHARS`], command output to [`MAX_OUTPUT_BYTES`], on a character boundary.
//! - `Tick` arrives every tick interval ([`AgentHostConfig`], 2 s by default).
//! - A monitor step (an input handled, plus the reads, finds and watches its outputs ask for) is timed
//!   once it returns. One terminal's monitor runs for about a poll interval at a time: past it,
//!   its remaining inputs wait, in order, behind the other terminals' work, and inputs arriving
//!   meanwhile join them. That slice alone bounds how long the other terminals wait, except for
//!   the one step under way: a step cannot be interrupted, and nothing ends a monitor for taking
//!   long, so a long but valid transcript line is never cut short. A step over the host's
//!   slow-step threshold (`SLOW_STEP`: 20 times the slowest valid step the `replay` bench
//!   measures, the one that completes a transcript line just under the parser's 16 MiB cap) is
//!   reported at `warn`. Isolating a slow step itself needs a thread per monitored terminal (the
//!   worker-thread follow-up).

/// So that the tests in here can use the fakes of those in `tests/`.
#[cfg(test)]
extern crate self as witty_agents;

mod antigravity;
mod claude;
mod codex;
#[cfg(any(test, feature = "conformance"))]
pub mod conformance;
mod control;
mod files;
mod generic;
mod guard;
mod hook_listener;
mod hook_settings;
mod host;
mod jsonl;
mod mcp_entry;
mod paths;
mod processes;
mod service;
mod settings_write;

pub use antigravity::AntigravityAdapter;
pub use claude::{CLAUDE_CODE_ID, ClaudeCodeAdapter, ClaudeConfig};
pub use codex::CodexAdapter;
pub use control::{
    AgentRow, Ancestor, Ancestors, CONTROL_SOCKET, Caller, ConnectionClosed, ConnectionId,
    ControlCall, ControlClient, ControlCloser, ControlListenError, ControlListener, ControlReply,
    ControlRequest, ControlSink, MessageRow, NOT_SHOWN, ReplySender, agent_among,
    control_socket_beside,
};
pub use generic::GenericAdapter;
pub use hook_listener::{HOOK_LINE_MAX, hook_line};
pub use host::{
    AgentHost, AgentHostConfig, AgentHostError, CommandRunner, Heard, HostMessaging, SystemRunner,
    Talk,
};
pub use processes::{SystemProcesses, system_ancestors};
pub use service::{AgentCmd, AgentService, LastSave};

/// How often the host sends [`AgentInput::Tick`](witty_core::AgentInput::Tick) by default
/// ([`AgentHostConfig`]). The Claude Code monitor re-reads its pidfile on every tick.
pub(crate) const TICK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Longest title the host passes on, in characters. Larger than the router's own cut
/// (`MAX_TITLE`), so the router's cut still happens.
pub const MAX_TITLE_CHARS: usize = 1024;
/// Longest command text the host passes on, in characters. Larger than the activity log's cut
/// (`MAX_COMMAND_CHARS` in `witty-core`).
pub const MAX_COMMAND_TEXT_CHARS: usize = 16 * 1024;
/// Longest command output the host passes on, in bytes. Larger than the activity log's per-entry
/// cap and the wire's `MAX_ACTIVITY_OUTPUT`, so the router's cut and its `truncated` flag still
/// happen.
pub const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
