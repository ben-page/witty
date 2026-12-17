//! The takeover protocol: what an old server and a new one say to each other over the socketpair the keeper
//! gives them (ADR-0037). One message per `SOCK_SEQPACKET` packet of at most [`TAKEOVER_MAX_PACKET`], encoded with
//! postcard like the keeper protocol, whose encoding it shares ([`encode`], [`decode`]); file descriptors travel
//! beside the packet (`fd_count` says how many).
//!
//! Old to new: `Welcome` (or `Refused`), `Layout` chunks, `Screen` chunks per terminal, `Listeners`, `StateDone`,
//! then `Released`. New to old: `Hello`, `Ready`. Either way, before `Released`: `Abort`.
//!
//! Two parts. The frozen part (`Hello`, `Welcome`, `Refused`, `Ready`, `Abort`, `Released`) is read by every build
//! of either side, so these variants keep their indices and fields forever:
//! `the_frozen_takeover_messages_keep_their_bytes` pins their bytes, written by hand and never regenerated. The
//! state part (`Layout`, `Screen`, `Listeners`, `StateDone`) is versioned by [`TAKEOVER_PROTO`]: the old server's
//! `Welcome` and the new one's `Hello` say it, and a side that does not speak the other's answers `Refused`.
//! Variant order is the wire format: a message is only ever appended, after `Released`.

use serde::{Deserialize, Serialize};

use crate::{TerminalId, WireText, WireVec};

pub use crate::keeper::{KeeperError, decode, encode};

/// The version of the state part of the takeover protocol, exchanged in `Hello` / `Welcome`.
pub const TAKEOVER_PROTO: u32 = 1;

/// The most bytes one `Layout` or `Screen` chunk carries: 60 KiB, so a chunk and its framing fit
/// [`TAKEOVER_MAX_PACKET`].
pub const TAKEOVER_CHUNK: usize = 60 * 1024;

/// The largest takeover packet, 64 KiB: a [`TAKEOVER_CHUNK`] and its framing. What a reader's buffer holds.
pub const TAKEOVER_MAX_PACKET: usize = 64 * 1024;

// The shared `decode` refuses a packet over the keeper protocol's cap, so a takeover packet must fit under it.
const _: () = assert!(TAKEOVER_MAX_PACKET <= crate::keeper::KEEPER_MAX_PACKET);

/// The most bytes of a build or an abort reason.
pub const TAKEOVER_TEXT: usize = 256;

/// The most descriptors a takeover message carries (`Listeners` carries 4): what a reader takes with a packet.
pub const TAKEOVER_MAX_FDS: usize = 4;

/// One byte chunk of the layout or of a terminal's screen.
pub type Chunk = WireVec<u8, TAKEOVER_CHUNK>;

/// A message between the old server and the new one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Takeover {
    /// New to old, first: the version of the state part the new server speaks. Frozen.
    Hello {
        /// The new server's [`TAKEOVER_PROTO`].
        proto: u32,
    },
    /// Old to new: the old server accepts the `Hello`. Frozen.
    Welcome {
        /// The old server's [`TAKEOVER_PROTO`].
        proto: u32,
        /// The old server's build text.
        build: WireText<TAKEOVER_TEXT>,
    },
    /// Old to new: the old server does not speak the new one's state part. Frozen.
    Refused {
        /// The old server's [`TAKEOVER_PROTO`].
        proto: u32,
    },
    /// Old to new: the next bytes of the saved layout (witty-persist's format); `last` ends it.
    Layout {
        /// At most [`TAKEOVER_CHUNK`] bytes.
        chunk: Chunk,
        /// Whether this chunk ends the layout.
        last: bool,
    },
    /// Old to new: the next VT bytes of one terminal's screen; `last` ends that terminal's.
    Screen {
        /// The terminal.
        terminal: TerminalId,
        /// At most [`TAKEOVER_CHUNK`] bytes.
        chunk: Chunk,
        /// Whether this chunk ends the terminal's screen.
        last: bool,
    },
    /// Old to new: the listeners and locks, 4 fds in this order: the `server.sock` listener, the `hooks.sock`
    /// listener, `server.lock`, `state.lock`.
    Listeners,
    /// Old to new: the state is complete.
    StateDone,
    /// New to old: the new server holds the state and is ready to take over. Frozen.
    Ready {
        /// Whether the new server kept the layout it was sent (it may have refused a newer one).
        kept_layout: bool,
    },
    /// Either way: the side that says it ends the upgrade. From the new server, it gives up, and the old one keeps
    /// serving; from the old one, it keeps serving or stops, and the new one must not take over, `Ready` said or not.
    /// Frozen.
    Abort {
        /// Why.
        reason: WireText<TAKEOVER_TEXT>,
    },
    /// Old to new: the old server has let go of everything; the new one is the server. Frozen.
    Released,
}

impl Takeover {
    /// The message's name, for logs: its variant alone, never its fields.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "Hello",
            Self::Welcome { .. } => "Welcome",
            Self::Refused { .. } => "Refused",
            Self::Layout { .. } => "Layout",
            Self::Screen { .. } => "Screen",
            Self::Listeners => "Listeners",
            Self::StateDone => "StateDone",
            Self::Ready { .. } => "Ready",
            Self::Abort { .. } => "Abort",
            Self::Released => "Released",
        }
    }

    /// How many file descriptors travel beside this message.
    #[must_use]
    pub fn fd_count(&self) -> usize {
        match self {
            Self::Listeners => 4,
            Self::Hello { .. }
            | Self::Welcome { .. }
            | Self::Refused { .. }
            | Self::Layout { .. }
            | Self::Screen { .. }
            | Self::StateDone
            | Self::Ready { .. }
            | Self::Abort { .. }
            | Self::Released => 0,
        }
    }
}
