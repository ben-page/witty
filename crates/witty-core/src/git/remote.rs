//! Repository bootstrap and transport. Remote names and short refs are separate inputs.
//! The adapter resolves them and pins advertised object IDs before confirmation.
use std::fmt;

/// Automatic branch refresh policy for approved repositories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fetch {
    /// Poll while any attached Git tab has opened the repository.
    pub enabled: bool,
    /// Fetch on the first opening, before the first interval.
    pub on_open: bool,
    /// Remove obsolete remote-tracking branches only.
    pub prune: bool,
    /// Polling period in minutes.
    pub minutes: u16,
}

impl Default for Fetch {
    fn default() -> Self {
        Self {
            enabled: true,
            on_open: true,
            prune: true,
            minutes: 5,
        }
    }
}

/// The shared default and optional override for this common Git directory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    /// Defaults shared by every repository.
    pub global: Fetch,
    /// Effective only when override is selected.
    pub local: Fetch,
    /// Whether the repository overrides the global policy.
    pub custom: bool,
}
impl Preferences {
    /// Policy shared by linked worktrees.
    #[must_use]
    pub fn effective(self) -> Fetch {
        if self.custom { self.local } else { self.global }
    }
    /// Keep the scheduler interval bounded, including on restore.
    #[must_use]
    pub fn valid(self) -> bool {
        [self.global, self.local]
            .iter()
            .all(|p| (1..=1440).contains(&p.minutes))
    }
}

/// Explicit strategy. Never defer to a surprising local pull default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Strategy {
    /// Stop if both sides have new commits.
    FastForward,
    /// Fast-forward when possible, otherwise merge.
    Merge,
    /// Replay local commits onto the reviewed incoming tip.
    Rebase,
}

/// Intent for a single fully qualified remote destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Publish a new ref or advance it without rewriting.
    Publish,
    /// Replace only the advertised old object, including on a forced update.
    Lease,
    /// Delete only the advertised object.
    Delete,
}

/// One checked transport, lookup or configuration request.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Save the global defaults and this repository's override.
    Preferences(Preferences),
    /// Create a fresh directory. No existing directory may be repurposed.
    New {
        /// Absolute new path.
        path: String,
        /// None initializes a local repository.
        source: Option<String>,
        /// Initial or remote branch. Empty accepts the Git default.
        branch: String,
    },
    /// View configured remotes and local incoming/outgoing commits.
    Inspect,
    /// Add one remote.
    Add {
        /// Short name.
        name: String,
        /// Location without embedded secrets.
        url: String,
    },
    /// Change a configured URL.
    Edit {
        /// Existing short name.
        name: String,
        /// New location.
        url: String,
    },
    /// Remove a remote and its tracking refs.
    Remove {
        /// Existing short name.
        name: String,
    },
    /// Update tracking refs.
    Fetch {
        /// Existing short name.
        name: String,
        /// Remove tracking refs with no advertised branch.
        prune: bool,
    },
    /// Fetch and integrate one remote branch into the current checkout.
    Pull {
        /// Existing short name.
        name: String,
        /// Remote branch.
        branch: String,
        /// Chosen integration strategy.
        strategy: Strategy,
    },
    /// Push a branch or tag, or delete the named destination.
    Push {
        /// Existing short name.
        name: String,
        /// Local short name. Empty for deletion.
        source: String,
        /// Remote short name.
        destination: String,
        /// Select the tag namespace on both sides.
        tag: bool,
        /// Operation on the destination.
        mode: Mode,
        /// Set upstream after publishing a local branch.
        track: bool,
    },
    /// Fetch a pull or merge request ref and check it out as a local branch or new linked worktree.
    CheckoutPullRequest {
        /// Existing short remote name.
        name: String,
        /// Validated `refs/pull/<n>/head` or `refs/merge-requests/<n>/head`.
        remote_ref: String,
        /// Validated local branch name (e.g. `pr/42` or `mr/17`).
        branch: String,
        /// Optional new absolute worktree path (`None` checks out in the current worktree).
        worktree_path: Option<String>,
    },
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Remote request (private)")
    }
}

/// Safe, abbreviated remote settings. Credentials never leave the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Peer {
    /// Configured remote name.
    pub name: String,
    /// Fetch URL or redacted display.
    pub url: String,
    /// Push URL when it differs.
    pub push: Option<String>,
}

/// Commit ID and single-line subject.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// Full commit ID.
    pub oid: String,
    /// Display subject.
    pub subject: String,
}

/// Local tracking information. Discovery never contacts a network peer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Details {
    /// Configured peers.
    pub remotes: Vec<Peer>,
    /// Incoming commits, newest first.
    pub incoming: Vec<Change>,
    /// Outgoing commits, newest first.
    pub outgoing: Vec<Change>,
    /// More entries exist than the display can hold.
    pub partial: bool,
}

/// Accept only GitHub `refs/pull/<n>/head` and GitLab `refs/merge-requests/<n>/head` refs.
#[must_use]
pub fn valid_pull_request_ref(remote_ref: &str) -> bool {
    let number = remote_ref
        .strip_prefix("refs/pull/")
        .or_else(|| remote_ref.strip_prefix("refs/merge-requests/"))
        .and_then(|rest| rest.strip_suffix("/head"));
    let Some(digits) = number else {
        return false;
    };
    !digits.is_empty()
        && digits.len() <= 20
        && digits.bytes().all(|b| b.is_ascii_digit())
        && digits.bytes().any(|b| b != b'0')
}

/// Accept ordinary remote transports and absolute local paths, without embedded secrets.
#[must_use]
pub fn valid_url(url: &str) -> bool {
    if url.len() > super::MAX_PATH
        || url.chars().any(super::label_control)
        || url.contains(['?', '#', '\\'])
    {
        return false;
    }
    if let Some(path) = url.strip_prefix("file://") {
        return super::valid_folder(path) && !path.starts_with("//");
    }
    if url.starts_with('/') {
        return super::valid_folder(url);
    }
    if url.chars().any(char::is_whitespace) {
        return false;
    }
    if let Some((scheme, tail)) = url.split_once("://") {
        if !matches!(scheme, "http" | "https" | "git" | "ssh") {
            return false;
        }
        let Some((host, path)) = tail.split_once('/') else {
            return false;
        };
        return !path.is_empty() && authority(host, scheme == "ssh");
    }
    // SCP-style syntax. Double colon would invoke a custom transport helper.
    let Some((host, path)) = url.split_once(':') else {
        return false;
    };
    !path.is_empty()
        && !path.starts_with([':', '-'])
        && !path.contains('@')
        && authority(host, true)
}

fn authority(host: &str, ssh: bool) -> bool {
    let host = if let Some((user, host)) = host.split_once('@') {
        if !ssh
            || user.is_empty()
            || user.starts_with('-')
            || !user
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        {
            return false;
        }
        host
    } else {
        host
    };
    !host.is_empty()
        && !host.starts_with(['-', ':'])
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-:[]".contains(&b))
}

#[test]
fn only_regular_transports_without_embedded_credentials_are_accepted() {
    for url in [
        "/a/b with space",
        "file:///srv/git",
        "https://host/project.git",
        "http://127.0.0.1:8000/path",
        "ssh://user@host:2222/project",
        "git@host:path/to/repo",
        "git://host/repo",
    ] {
        assert!(valid_url(url), "{url}");
    }
    for url in [
        "",
        "-oProxyCommand",
        "ext::sh execute",
        "helper::url",
        "ssh://user:pass@host/path",
        "https://user@host/repo",
        "https://host/x?token=secret",
        "http://host/a#frag",
        "https://user:password@host",
        "/a/../b",
        "./relative/path",
        "ssh://-bad/path",
        "ssh://user%3apassword@host/repo",
        "file://foreign/path",
        "http://host\n/new",
        "a@b@c:foo",
        "x:::y",
        "https://host/\u{202e}abc",
        "ftp://host/project",
    ] {
        assert!(!valid_url(url), "{url}");
    }
}
