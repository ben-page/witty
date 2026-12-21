//! One explicitly selected destination. The adapter revalidates all fields and
//! resolves every existing peer and ref against the repository.
use crate::{WirePath, WireText, WireVec, review::Oid};
pub use domain::{Mode, Strategy};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::remote as domain;

pub use domain::{Fetch, Preferences};

#[derive(Serialize, Deserialize)]
#[serde(remote = "Fetch")]
struct WireFetch {
    enabled: bool,
    on_open: bool,
    prune: bool,
    minutes: u16,
}

/// Checked fetch settings sent between Git tabs and the server.
#[derive(Serialize, Deserialize)]
#[serde(remote = "Preferences")]
pub(crate) struct WirePreferences {
    #[serde(with = "WireFetch")]
    global: Fetch,
    #[serde(with = "WireFetch")]
    local: Fetch,
    custom: bool,
}

/// Branch, tag or remote name.
pub type Name = WireText<1024>;
/// Absolute local path or a transport address without secrets.
pub type Url = WireText<4096>;

#[derive(Serialize, Deserialize)]
#[serde(remote = "Mode")]
enum WireMode {
    Publish,
    Lease,
    Delete,
}

#[derive(Serialize, Deserialize)]
#[serde(remote = "Strategy")]
enum WireStrategy {
    FastForward,
    Merge,
    Rebase,
}

/// One checked transport, lookup or configuration request.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
pub enum Request {
    /// Create a fresh directory. No existing directory may be repurposed.
    New {
        /// Absolute new path.
        path: WirePath,
        /// None initializes a local repository.
        source: Option<Url>,
        /// Initial or remote branch. Empty accepts the Git default.
        branch: Name,
    },
    /// View configured remotes and local incoming/outgoing commits.
    Inspect,
    /// Add one remote.
    Add {
        /// Short name.
        name: Name,
        /// Location without embedded secrets.
        url: Url,
    },
    /// Change a configured URL.
    Edit {
        /// Existing short name.
        name: Name,
        /// New location.
        url: Url,
    },
    /// Remove a remote and its tracking refs.
    Remove {
        /// Existing short name.
        name: Name,
    },
    /// Update tracking refs.
    Fetch {
        /// Existing short name.
        name: Name,
        /// Remove tracking refs with no advertised branch.
        prune: bool,
    },
    /// Fetch and integrate one remote branch into the current checkout.
    Pull {
        /// Existing short name.
        name: Name,
        /// Remote branch.
        branch: Name,
        /// Chosen integration strategy.
        #[serde(with = "WireStrategy")]
        strategy: Strategy,
    },
    /// Push a branch or tag, or delete the named destination.
    Push {
        /// Existing short name.
        name: Name,
        /// Local short name. Empty for deletion.
        source: Name,
        /// Remote short name.
        destination: Name,
        /// Select the tag namespace on both sides.
        tag: bool,
        /// Operation on the destination.
        #[serde(with = "WireMode")]
        mode: Mode,
        /// Set upstream after publishing a local branch.
        track: bool,
    },
    /// Save the global defaults and this repository's override.
    Preferences(#[serde(with = "WirePreferences")] Preferences),
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Remote request (private)")
    }
}

/// Safe, abbreviated remote settings. Credentials never leave the server.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Configured remote name.
    pub name: Name,
    /// Fetch URL or redacted display.
    pub url: Url,
    /// Push URL when it differs.
    pub push: Option<Url>,
}

/// Commit ID and single-line subject.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Full commit ID.
    pub oid: Oid,
    /// Display subject.
    pub subject: WireText<1024>,
}

/// Local tracking information. Discovery never contacts a network peer.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// Configured peers.
    pub remotes: WireVec<Peer, 128>,
    /// Incoming commits, newest first.
    pub incoming: WireVec<Change, 128>,
    /// Outgoing commits, newest first.
    pub outgoing: WireVec<Change, 128>,
    /// More entries exist than the display can hold.
    pub partial: bool,
}

impl Request {
    pub(super) fn resolve(&self) -> domain::Request {
        use domain::Request as D;
        match self {
            Self::Preferences(settings) => D::Preferences(*settings),
            Self::Inspect => D::Inspect,
            Self::New {
                path,
                source,
                branch,
            } => D::New {
                path: path.to_string(),
                source: source.as_ref().map(ToString::to_string),
                branch: branch.to_string(),
            },
            Self::Add { name, url } => D::Add {
                name: name.to_string(),
                url: url.to_string(),
            },
            Self::Edit { name, url } => D::Edit {
                name: name.to_string(),
                url: url.to_string(),
            },
            Self::Remove { name } => D::Remove {
                name: name.to_string(),
            },
            Self::Fetch { name, prune } => D::Fetch {
                name: name.to_string(),
                prune: *prune,
            },
            Self::Pull {
                name,
                branch,
                strategy,
            } => D::Pull {
                name: name.to_string(),
                branch: branch.to_string(),
                strategy: *strategy,
            },
            Self::Push {
                name,
                source,
                destination,
                tag,
                mode,
                track,
            } => D::Push {
                name: name.to_string(),
                source: source.to_string(),
                destination: destination.to_string(),
                tag: *tag,
                mode: *mode,
                track: *track,
            },
        }
    }
}

impl From<&domain::Details> for Details {
    fn from(d: &domain::Details) -> Self {
        let list = |v: &[domain::Change]| {
            WireVec::cut(
                v.iter()
                    .map(|c| Change {
                        oid: Oid::cut(&c.oid),
                        subject: WireText::cut(&c.subject),
                    })
                    .collect(),
            )
        };
        Self {
            remotes: WireVec::cut(
                d.remotes
                    .iter()
                    .map(|p| Peer {
                        name: Name::cut(&p.name),
                        url: Url::cut(&p.url),
                        push: p.push.as_ref().map(Url::cut),
                    })
                    .collect(),
            ),
            incoming: list(&d.incoming),
            outgoing: list(&d.outgoing),
            partial: d.partial,
        }
    }
}
