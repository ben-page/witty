//! Bounded, private Git operations. The server holds selection evidence and the actual
//! command while the user decides. Confirmation never resends a request or draft.
//! Requests for `stage`, `manage`, `integration` and `remote` are distinct types.
pub mod extensions;
pub mod integration;
pub mod local;
pub mod manage;
pub mod recovery;
pub mod remote;
pub mod rewrite;
pub mod stage;

use crate::{
    WirePath, WireText,
    review::{Oid, Selections},
};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::write as domain;

/// Client controls for one tab. Every command except Prepare, Watch, Tick and Recover
/// refers to a server-issued operation ID or the current subscription.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Read details or prepare an action, without executing it.
    Prepare(Request),
    /// Apply a previously reviewed plan.
    Confirm(u64),
    /// Stop waiting, or interrupt the child with no promise of rollback.
    Cancel(u64),
    /// One reply bound to the original operation and prompt.
    Reply {
        /// Operation ID.
        operation: u64,
        /// Per-operation prompt nonce.
        challenge: u64,
        /// None declines. Never echoed, persisted or logged.
        answer: Option<WireText<4096>>,
    },
    /// Reattach to the current operation or its last outcome.
    Recover,
    /// Request a reviewed subscription to tracking updates for one peer.
    Watch(remote::Name),
    /// Fetch a previously approved peer, with interactive helpers disabled.
    Tick,
    /// Disable the subscription.
    Stop,
}

/// Private data must be invisible even if the outer message is debug-printed.
impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git command (private)")
    }
}

/// A selection from an approved repository or an explicit new directory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Index, working files and commits.
    Stage(Box<stage::Request>),
    /// Branches, tags, stashes and linked worktrees.
    Manage(Box<manage::Request>),
    /// Sequencer commands and conflict resolution.
    Integration(Box<integration::Request>),
    /// Initialization, transport and settings.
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

impl Request {
    /// Translate published selections back to exact server values.
    ///
    /// # Errors
    /// Reject invalid or stale row, patch, conflict and commit handles.
    pub fn resolve(
        &self,
        basis: &domain::Basis,
        selection: &impl Selections,
    ) -> Result<domain::Request, domain::Problem> {
        use domain::Request as R;
        Ok(match self {
            Self::Stage(r) => R::Stage(Box::new(r.resolve(basis, selection)?)),
            Self::Manage(r) => R::Manage(Box::new(r.resolve(basis, selection)?)),
            Self::Integration(r) => R::Integration(Box::new(r.resolve(basis, selection)?)),
            Self::Remote(r) if !matches!(**r, remote::Request::New { .. }) => {
                R::Remote(Box::new(r.resolve()))
            }
            Self::Rewrite(r) => R::Rewrite(Box::new(r.resolve(basis, selection)?)),
            Self::Recovery(r) => R::Recovery(Box::new(r.resolve(basis, selection)?)),
            Self::Extensions(r) => R::Extensions(Box::new(r.resolve(basis, selection)?)),
            Self::Local(r) => R::Local(Box::new(r.resolve(basis, selection)?)),
            Self::Remote(_) => return Err(domain::Problem::invalid()),
        })
    }

    /// Resolve only the special request available without a repository.
    #[must_use]
    pub fn creation(&self) -> Option<domain::Request> {
        if let Self::Remote(r) = self
            && matches!(**r, remote::Request::New { .. })
        {
            Some(domain::Request::Remote(Box::new(r.resolve())))
        } else {
            None
        }
    }
}

/// Only delivered to the requesting window. Never put file contents in diagnostics.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Details {
    /// Composer defaults.
    Stage(Box<stage::Details>),
    /// Reference, protection and stash information.
    Manage(Box<manage::Details>),
    /// Editable conflict data.
    Integration(Box<integration::Details>),
    /// Incoming and outgoing commits.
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

impl From<&domain::Details> for Details {
    fn from(d: &domain::Details) -> Self {
        use domain::Details as D;
        match d {
            D::Stage(s) => Self::Stage(Box::new(stage::Details::from(s.as_ref()))),
            D::Manage(s) => Self::Manage(Box::new(manage::Details::from(s.as_ref()))),
            D::Integration(s) => {
                Self::Integration(Box::new(integration::Details::from(s.as_ref())))
            }
            D::Rewrite(s) => Self::Rewrite(Box::new(rewrite::Details::from(s.as_ref()))),
            D::Recovery(s) => Self::Recovery(Box::new(recovery::Details::from(s.as_ref()))),
            D::Extensions(s) => Self::Extensions(Box::new(extensions::Details::from(s.as_ref()))),
            D::Local(s) => Self::Local(Box::new(local::Details::from(s.as_ref()))),
            D::Remote(s) => Self::Remote(Box::new(remote::Details::from(s.as_ref()))),
        }
    }
}

/// Server-owned operation progress and outcomes, separate from cancellable reads.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// Current step, safe for a status line.
    Progress(WireText<512>),
    /// Review the consequences before allowing the operation.
    Review(Box<Review>),
    /// One request to the initiating, attached window.
    Prompt {
        /// Unique within this operation.
        challenge: u64,
        /// The type determines the control and whether input is masked.
        #[serde(with = "WirePrompt")]
        kind: Prompt,
        /// Fixed question or verified host and fingerprint.
        text: WireText<2048>,
    },
    /// Completed a lookup that did not require a change.
    Details(Details),
    /// Final status, also available on reattach.
    Finished(Box<Outcome>),
    /// Nothing is running or retained for this target.
    Idle,
}

impl fmt::Debug for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git event (private)")
    }
}

pub use domain::Prompt;
#[derive(Serialize, Deserialize)]
#[serde(remote = "Prompt")]
enum WirePrompt {
    Secret,
    Username,
    Host,
}

/// Visible part of a server-side plan. No proof bytes, raw paths or helper data.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    /// Canonical path or new destination.
    pub folder: WirePath,
    /// Action label.
    pub title: WireText<256>,
    /// Consequences, affected paths, object IDs and preview text.
    pub description: WireText<{ 2 * 1024 * 1024 }>,
    /// Confirmation button label.
    pub confirm: WireText<64>,
    /// Highlight irreversible effects.
    pub destructive: bool,
    /// The user is opting in to regular unattended fetches for this peer.
    pub watch: Option<remote::Name>,
}

/// The status to show after an operation. Re-read the repository on all attempted changes.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::struct_excessive_bools)] // Each flag is an independent UI decision.
pub struct Outcome {
    /// The adapter reported success.
    pub success: bool,
    /// A process may have made changes, even if it failed.
    pub refresh: bool,
    /// Check actual state before attempting the operation again.
    pub uncertain: bool,
    /// Completion status for the presenter.
    pub message: WireText<4096>,
    /// Safe, user-visible details.
    pub detail: WireText<131_072>,
    /// Optional newly created folder.
    pub open: Option<WirePath>,
    /// Resulting commit.
    pub commit: Option<Oid>,
    /// New background fetch setting, only sent after successful consent.
    pub watch: Option<remote::Name>,
}

impl Outcome {
    /// Resolve a completed command without forwarding any subprocess output.
    #[must_use]
    pub fn from_result(result: Result<domain::Success, domain::Problem>, refresh: bool) -> Self {
        match result {
            Ok(s) => Self {
                success: true,
                refresh,
                message: WireText::cut(s.message),
                detail: WireText::cut(s.detail),
                open: s.open.and_then(WirePath::new),
                commit: s.commit.map(Oid::cut),
                ..Self::default()
            },
            Err(p) => Self {
                refresh,
                message: WireText::cut(p.message),
                uncertain: p.uncertain,
                ..Self::default()
            },
        }
    }
}
