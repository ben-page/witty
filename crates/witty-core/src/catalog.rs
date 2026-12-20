//! Saved workspace folders, shared by the user's windows independently of live sessions.

use crate::{StoreError, WorkspaceId};
use std::collections::BTreeSet;
use std::sync::Arc;

/// One snapshot of the manager. Hiding a folder leaves its sources intact.
#[derive(Debug, Default)]
pub struct WorkspaceCatalog {
    /// Canonical scan roots.
    pub roots: Vec<String>,
    /// Union of manually added folders and each root's last scan.
    pub folders: BTreeSet<String>,
    /// Folders excluded even after another scan.
    pub hidden: BTreeSet<String>,
    /// Hidden live workspaces that have no directory binding.
    pub hidden_ids: BTreeSet<WorkspaceId>,
    /// A scan could only cover part of the requested tree.
    pub warning: Option<String>,
}

/// A change affects only the manager, never a session or the contents of a folder.
#[derive(Debug, PartialEq, Eq)]
pub enum CatalogRequest {
    /// Read the saved snapshot without scanning.
    Load,
    /// Scan a new directory once. Re-adding an existing root is a no-op.
    AddRoot(String),
    /// Forget this root's scan results.
    RemoveRoot(String),
    /// Refresh one saved root, or all of them.
    Rescan(Option<String>),
    /// Keep an explicit reference even if a scan no longer finds it.
    AddFolder(String),
    /// Exclude this directory from the manager.
    HideFolder(String),
    /// Undo a directory exclusion.
    RestoreFolder(String),
    /// Exclude a live workspace without a directory.
    HideWorkspace(WorkspaceId),
    /// Undo a live workspace exclusion.
    RestoreWorkspace(WorkspaceId),
}

/// Blocking client port for a background worker. Each call returns the resulting global
/// snapshot or an error reading the folder or updating the store. Writers merge their
/// changes with the latest saved state, even when another window edits during a scan.
pub type CatalogPort =
    Arc<dyn Fn(CatalogRequest) -> Result<WorkspaceCatalog, StoreError> + Send + Sync>;
