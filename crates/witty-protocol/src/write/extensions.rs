//! Bounded requests for optional Git tools. The `tests` pin the wire tags and
//! check selection authority before dispatch.

use super::manage::Name;
use crate::{
    WirePath, WireText,
    review::{Oid, Selections},
};
use serde::{Deserialize, Serialize};
use std::fmt;
use witty_core::git::{
    MAX_PATH, RefKind, extensions as core,
    manage::valid_name,
    write::{Basis, Problem},
};

/// A relative file name or a Git attributes pattern.
pub type Path = WireText<MAX_PATH>;
/// An inspection or a request for a confirmation plan.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Look for the enclosing superproject.
    Parent,
    /// Act on one indexed checkout.
    Submodule(u32, Module),
    /// Check a server-selected commit.
    Commit(Oid),
    /// Check the tag object itself.
    Tag(u32),
    /// Add a Git LFS tracking pattern.
    Track(Path),
    /// Use the named remote for Git LFS.
    Lfs(Name, Lfs),
    /// Set up git-flow with its default branch names.
    InitFlow,
    /// Create a git-flow branch.
    Start(Flow, Name),
    /// Integrate a git-flow branch locally.
    Finish(Flow, Name),
}

/// A non-recursive submodule action.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Module {
    /// Register the URL in this repository.
    Init,
    /// Check out the recorded gitlink.
    Update,
    /// Synchronize the registered URL.
    Sync,
}

/// An explicit network operation using Git LFS.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lfs {
    /// Download objects for HEAD.
    Fetch,
    /// Download and populate the working copy.
    Pull,
    /// Query current locks.
    Locks,
    /// Request a lock by path.
    Lock(Path),
    /// Release a lock without forcing it.
    Unlock(Path),
}

/// Branch categories supported by git-flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Flow {
    /// A development branch.
    Feature,
    /// A release candidate.
    Release,
    /// A fix based on production.
    Hotfix,
}

/// Read-only results. No unfiltered helper output.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Details {
    /// The canonical superproject checkout, when available.
    Parent(Option<WirePath>),
    /// Signature verification for an immutable object.
    Signature {
        /// Exact commit or tag object ID.
        at: Oid,
        /// Verification result, including signer information when available.
        status: WireText<4096>,
    },
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git tools request")
    }
}
impl fmt::Debug for Lfs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("LFS operation")
    }
}
impl fmt::Debug for Details {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Git tools result")
    }
}

impl Request {
    pub(crate) fn valid(&self) -> bool {
        match self {
            Self::Track(pattern) => core::valid_path(pattern),
            Self::Lfs(remote, action) => {
                valid_name(remote)
                    && match action {
                        Lfs::Lock(file) | Lfs::Unlock(file) => core::valid_path(file),
                        Lfs::Fetch | Lfs::Pull | Lfs::Locks => true,
                    }
            }
            Self::Start(_, name) | Self::Finish(_, name) => valid_name(name),
            Self::Parent
            | Self::Submodule(..)
            | Self::Commit(_)
            | Self::Tag(_)
            | Self::InitFlow => true,
        }
    }

    pub(crate) fn resolve(
        &self,
        basis: &Basis,
        selection: &impl Selections,
    ) -> Result<core::Request, Problem> {
        use core::Request as R;
        if !self.valid() {
            return Err(Problem::invalid());
        }
        Ok(match self {
            Self::Parent => R::Parent,
            Self::Submodule(row, action) => {
                if *row as usize >= basis.board.submodules.len() {
                    return Err(Problem::stale());
                }
                R::Submodule(
                    *row,
                    match action {
                        Module::Init => core::Module::Init,
                        Module::Update => core::Module::Update,
                        Module::Sync => core::Module::Sync,
                    },
                )
            }
            Self::Commit(oid) => R::Commit(selection.oid(oid)?),
            Self::Tag(row) => {
                if !basis
                    .board
                    .references
                    .get(*row as usize)
                    .is_some_and(|r| r.kind == RefKind::Tag)
                    || !matches!(basis.board.manage.refs.get(*row as usize), Some(Some(_)))
                {
                    return Err(Problem::invalid());
                }
                R::Tag(*row)
            }
            Self::Track(pattern) => R::Track(pattern.to_string()),
            Self::Lfs(name, action) => R::Lfs(
                name.to_string(),
                match action {
                    Lfs::Fetch => core::Lfs::Fetch,
                    Lfs::Pull => core::Lfs::Pull,
                    Lfs::Locks => core::Lfs::Locks,
                    Lfs::Lock(file) => core::Lfs::Lock(file.to_string()),
                    Lfs::Unlock(file) => core::Lfs::Unlock(file.to_string()),
                },
            ),
            Self::InitFlow => R::InitFlow,
            Self::Start(kind, name) => R::Start((*kind).into(), name.to_string()),
            Self::Finish(kind, name) => R::Finish((*kind).into(), name.to_string()),
        })
    }
}

impl From<Flow> for core::Flow {
    fn from(kind: Flow) -> Self {
        match kind {
            Flow::Feature => Self::Feature,
            Flow::Release => Self::Release,
            Flow::Hotfix => Self::Hotfix,
        }
    }
}

impl From<&core::Details> for Details {
    fn from(d: &core::Details) -> Self {
        match d {
            core::Details::Parent(path) => Self::Parent(path.as_deref().and_then(WirePath::new)),
            core::Details::Signature { at, status } => Self::Signature {
                at: Oid::cut(at),
                status: WireText::cut(status),
            },
        }
    }
}

#[cfg(test)]
mod tests;
