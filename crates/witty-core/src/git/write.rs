//! Commands originate in a window, but only the server holds the review evidence and
//! the confirmed plan. A preview never grants the client an arbitrary command line.

use super::{
    Failure, Identity, Snapshot, extensions, integration, local, manage, recovery, remote, rewrite,
    stage,
};
use std::{fmt, sync::Arc};

/// The publications the user could see when choosing a command. References are cheap
/// to share between the router and workers, even for a large diff.
#[derive(Clone, Default)]
pub struct Basis {
    /// Request number of the status board.
    pub generation: u64,
    /// Original rows, including unescaped path bytes and private file stamps.
    pub board: Arc<Snapshot>,
    /// Most recently displayed working patch and its receipt.
    pub patch: Option<(u64, Arc<super::Preview>)>,
    /// Private, exact conflict stages corresponding to the open resolver.
    pub ticket: Option<(u64, Arc<integration::Ticket>)>,
}

/// One typed lookup or command. Never stored in a log or a workspace layout.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Index, working files and commits.
    Stage(Box<stage::Request>),
    /// References, stashes and linked checkouts.
    Manage(Box<manage::Request>),
    /// Conflict resolution and sequencer commands.
    Integration(Box<integration::Request>),
    /// Repository setup, configuration and transport.
    Remote(Box<remote::Request>),
    /// Rewrite tools.
    Rewrite(Box<rewrite::Request>),
    /// Recovery tools.
    Recovery(Box<recovery::Request>),
    /// Extensions tools.
    Extensions(Box<extensions::Request>),
    /// Local tools.
    Local(Box<local::Request>),
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git request (private)")
    }
}

/// Results of a user-requested lookup, never a receipt for a write.
#[derive(Clone, PartialEq, Eq)]
pub enum Details {
    /// Commit preparation.
    Stage(Box<stage::Details>),
    /// Stash and reference inspection.
    Manage(Box<manage::Details>),
    /// Conflict contents and sequencer details.
    Integration(Box<integration::Details>),
    /// Local or remote reference state.
    Remote(Box<remote::Details>),
    /// Rewrite tools.
    Rewrite(Box<rewrite::Details>),
    /// Recovery tools.
    Recovery(Box<recovery::Details>),
    /// Extensions tools.
    Extensions(Box<extensions::Details>),
    /// Local tools.
    Local(Box<local::Details>),
}

impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git details (private)")
    }
}

/// A successful lookup, or a proposed write which still needs confirmation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Prepared {
    /// Send this read result to the initiating tab.
    Details(Details),
    /// Show the plan and keep it server-side until the user decides.
    Confirm(Preview),
}

/// Evidence compared again before the actual write. Only presentation fields go on the wire.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Preview {
    /// Short action name.
    pub title: String,
    /// What will change, including the files and objects involved.
    pub description: String,
    /// The affirmative button label.
    pub confirm: String,
    /// Requires explicit destructive confirmation.
    pub destructive: bool,
    /// Deterministic, adapter-private evidence. Can include exact input bytes.
    pub proof: Vec<u8>,
    /// Canonical paths which must be free of live Witty users before acting.
    pub exclusive: Vec<String>,
    /// The checked effective endpoint for a proposed recurring fetch, never an arbitrary URL from a client.
    pub watch: Option<String>,
}

impl fmt::Debug for Preview {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Preview")
            .field("destructive", &self.destructive)
            .finish_non_exhaustive()
    }
}

/// An outcome that can survive the initiating window. Keep drafts and credentials out.
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct Success {
    /// Summary.
    pub message: String,
    /// Additional safe information for the owner.
    pub detail: String,
    /// Offer a new Git tab or terminal here.
    pub open: Option<String>,
    /// New commit ID, when applicable.
    pub commit: Option<String>,
}

impl Success {
    /// Simple successful outcome.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            ..Self::default()
        }
    }
}

/// User-facing failure. No raw command line or unrestricted stderr.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Reason and recovery guidance.
    pub message: String,
    /// Actual state needs inspection. An interruption does not imply rollback.
    pub uncertain: bool,
}

impl Problem {
    /// A safe explanation.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            uncertain: false,
        }
    }

    /// Evidence no longer matches the checkout.
    #[must_use]
    pub fn stale() -> Self {
        Self::new("The repository changed. Refresh and review the affected files and refs again.")
    }

    /// A request is invalid for the current selection.
    #[must_use]
    pub fn invalid() -> Self {
        Self::new("This action is unavailable for that selection. Refresh and choose again.")
    }

    /// An interrupted operation might already have taken effect.
    #[must_use]
    pub fn uncertain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            uncertain: true,
        }
    }
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Replaced | Failure::Repository => Self::new(
                "The repository is unavailable or was replaced. Reopen it and check the path.",
            ),
            Failure::Invalid | Failure::Base | Failure::Editor => Self::invalid(),
            Failure::Cancelled => Self::new("Cancelled before the change."),
            Failure::Timeout => {
                Self::new("Git took too long to check the repository. Refresh before retrying.")
            }
            Failure::Unavailable => Self::new("Git is unavailable or lacks a required option."),
            Failure::TooOld(found) => Self::new(found.too_old()),
            Failure::Trust => Self::new("Check permissions on the Witty state directory."),
            Failure::Busy => Self::new("Git is busy. Wait for the current operation to finish."),
            Failure::Read => {
                Self::new("Git could not verify the repository. Inspect its status and refresh.")
            }
        }
    }
}

/// Prompt classes for a single interaction, never cached by Witty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prompt {
    /// A passphrase, password, token or PIN.
    Secret,
    /// A login name.
    Username,
    /// An SSH host key, requiring a deliberate choice.
    Host,
}

/// Cancellation, bounded progress and prompt routing supplied by the server.
pub trait Control: Sync {
    /// Check even while a subprocess produces no output.
    fn cancelled(&self) -> bool {
        false
    }
    /// Non-sensitive status only.
    fn progress(&self, _message: &str) {}
    /// Missing window, timeout, background task and explicit decline all fail closed.
    fn prompt(&self, _kind: Prompt, _message: &str) -> Option<String> {
        None
    }
    /// Unattended operations cannot use interactive helpers.
    fn background(&self) -> bool {
        false
    }
    /// The effective address approved for the repository’s unattended fetches.
    fn permitted_peer(&self) -> Option<&str> {
        None
    }
}

impl Control for () {}

/// Blocking adapter used only by supervised workers. Only init and clone accept
/// an absent identity and those use a checked new destination.
pub trait Writer: Send + Sync {
    /// Read details or freeze a proposed operation.
    ///
    /// # Errors
    /// Reject unavailable or changed selections and unsafe operations.
    fn prepare(
        &self,
        id: Option<&Identity>,
        basis: &Basis,
        request: &Request,
        control: &dyn Control,
    ) -> Result<Prepared, Problem>;

    /// Revalidate under the repository write slot and execute at most once.
    ///
    /// # Errors
    /// Reject stale evidence or failed commands. An interrupted action can have effects.
    fn apply(
        &self,
        id: Option<&Identity>,
        basis: &Basis,
        request: &Request,
        plan: &Preview,
        control: &dyn Control,
    ) -> Result<Success, Problem>;
}
