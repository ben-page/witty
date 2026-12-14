//! What a newer build's server needs to take over from an older one (ADR-0037, "The handoff"), besides its
//! configuration: the channel the keeper paired it with, the older server's pid, how to bind its own listeners
//! when it is handed none, how to install its shell integration once it holds the server, and (for the abort tests
//! only) where to give up on purpose. [`take_over`](crate::take_over) runs it.

use jetty_platform::{Listener, SeqStream};
use jetty_pty::IntegrationDir;

use crate::ServerLocks;

/// What a server listens on and the locks it holds: what an upgrade's new server is handed in the state part, or
/// binds and takes itself once the older server let go of them without handing them over.
pub struct Listeners {
    /// The `server.sock` listener: windows connect here.
    pub server: Listener,
    /// The `hooks.sock` listener, `None` without one: agents' hooks then stay silent.
    pub hooks: Option<Listener>,
    /// The server and state locks, held for as long as the server runs and handed over in a later upgrade; `None`
    /// refuses a later upgrade.
    pub locks: Option<ServerLocks>,
}

/// Binds this server's own listeners and takes its locks (`Err` says why not), for an upgrade whose older server
/// speaks another version of the state part and so hands nothing over (fallback step 3). Called once, after the
/// older server said `Released` and its process exited (or a bound waiting for that passed), on the takeover
/// thread: it may wait, bounded, for the locks.
pub type BindOwn = Box<dyn FnOnce() -> Result<Listeners, String> + Send>;

/// Installs this build's shell integration scripts, `None` when they could not be (logged: shells then start
/// without them). Called once, on the takeover thread, after the older server said `Released` and this server holds
/// its listeners, before any shell starts: until then the older server's scripts serve its shells, and an upgrade
/// that aborts leaves them so (ADR-0055).
pub type InstallIntegration = Box<dyn FnOnce() -> Option<IntegrationDir> + Send>;

/// A point of the takeover where the new server gives up on purpose: the abort tests' fault injection
/// (`jetty-server-app`'s `takeover-faults` feature). A shipped server never sets one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TakeoverStage {
    /// Before `Hello`.
    Hello,
    /// The state part received (or refused).
    State,
    /// The terminals taken from the keeper and built, paused.
    Terminals,
    /// The layout restored.
    Restore,
    /// About to say `Ready`: the takeover thread says `Abort` instead.
    Ready,
    /// `Released` read: the older server let go of everything and exits, so the new server fails after `Ready`.
    Released,
}

impl TakeoverStage {
    /// Every stage, in the order the takeover reaches them.
    pub const ALL: [Self; 6] = [
        Self::Hello,
        Self::State,
        Self::Terminals,
        Self::Restore,
        Self::Ready,
        Self::Released,
    ];

    /// The stage's name, as `JETTY_TAKEOVER_FAIL` gives it and an injected abort's reason says it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Hello => "hello",
            Self::State => "state",
            Self::Terminals => "terminals",
            Self::Restore => "restore",
            Self::Ready => "ready",
            Self::Released => "released",
        }
    }

    /// The stage named `name` ([`name`](Self::name)), if any.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// A newer build's server taking over from an older one: what [`take_over`](crate::take_over) needs besides the
/// configuration.
pub struct Upgrade {
    /// This server's end of the handoff channel to the older server (the keeper's `HandoffChannel`).
    pub channel: SeqStream,
    /// The older server's pid: whose terminals this server takes from the keeper (`TakeTerminals`), and whose exit
    /// it waits for before binding listeners of its own.
    pub old: u32,
    /// Binds this server's own listeners, when the older server hands none over.
    pub bind_own: BindOwn,
    /// Installs this server's shell integration scripts once it holds the server.
    pub install_integration: InstallIntegration,
    /// Where to give up on purpose; `None` in a shipped server.
    pub fail_at: Option<TakeoverStage>,
    /// The takeover version this server says in `Hello` and expects in `Welcome`: `TAKEOVER_PROTO` in a shipped
    /// server (the step-3 tests set another, as a newer build's would be).
    pub speaks: u32,
}
