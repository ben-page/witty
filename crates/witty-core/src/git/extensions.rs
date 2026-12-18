//! Explicit repository tools. Remote names, file patterns and short branch names
//! are separate arguments. Existing tags and submodules are always snapshot rows.

/// An inspection or a request for a confirmation plan.
#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    /// Look for the enclosing superproject.
    Parent,
    /// Act on one indexed checkout.
    Submodule(u32, Module),
    /// Check a server-selected commit.
    Commit(String),
    /// Check the tag object itself.
    Tag(u32),
    /// Add a Git LFS tracking pattern.
    Track(String),
    /// Use the named remote for Git LFS.
    Lfs(String, Lfs),
    /// Set up git-flow with its default branch names.
    InitFlow,
    /// Create a git-flow branch.
    Start(Flow, String),
    /// Integrate a git-flow branch locally.
    Finish(Flow, String),
}

/// A non-recursive submodule action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Module {
    /// Register the URL in this repository.
    Init,
    /// Check out the recorded gitlink.
    Update,
    /// Synchronize the registered URL.
    Sync,
}

/// An explicit network operation using Git LFS.
#[derive(Clone, PartialEq, Eq)]
pub enum Lfs {
    /// Download objects for HEAD.
    Fetch,
    /// Download and populate the working copy.
    Pull,
    /// Query current locks.
    Locks,
    /// Request a lock by path.
    Lock(String),
    /// Release a lock without forcing it.
    Unlock(String),
}

/// Branch categories supported by git-flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// A development branch.
    Feature,
    /// A release candidate.
    Release,
    /// A fix based on production.
    Hotfix,
}

/// Read-only results. No unfiltered helper output.
#[derive(Clone, PartialEq, Eq)]
pub enum Details {
    /// The canonical superproject checkout, when available.
    Parent(Option<String>),
    /// Signature verification for an immutable object.
    Signature {
        /// Exact commit or tag object ID.
        at: String,
        /// Verification result, including signer information when available.
        status: String,
    },
}

/// Require one unambiguous relative path or tracking pattern. Git LFS uses
/// slash-separated paths and accepts patterns in the tracking command only.
#[must_use]
pub fn valid_path(value: &str) -> bool {
    value.len() <= super::MAX_PATH
        && !value.starts_with('-')
        && !value.contains('\\')
        && !value.chars().any(super::label_control)
        && value
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}
