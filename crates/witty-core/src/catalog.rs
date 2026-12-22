//! Saved workspace folders, shared by the user's windows independently of live sessions.

use crate::{StoreError, WorkspaceId};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// One snapshot of the manager. Hiding a folder leaves its sources intact.
#[derive(Debug, Default)]
pub struct WorkspaceCatalog {
    /// Reusable workspace templates. Each complete tree begins another terminal tab.
    pub layouts: BTreeMap<String, Vec<TemplateNode>>,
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
#[derive(Debug, PartialEq)]
pub enum CatalogRequest {
    /// Save a new layout under an unused name.
    SaveLayout(String, Vec<TemplateNode>),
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

/// A reusable flat preorder layout with no session data. Each complete tree is one tab.
#[derive(Clone, Debug, PartialEq)]
pub enum TemplateNode {
    /// A profile reference resolved from current settings at launch.
    Pane {
        /// None is the shell, requiring review even if the user has a default agent.
        profile: Option<String>,
        /// Explicit working folder, when known.
        folder: Option<String>,
        /// Stack membership or floating order, relative to this tab.
        layer: Option<crate::PaneLayer>,
        /// Whether to start with activity open.
        activity: bool,
    },
    /// A branch followed by both children in reading order.
    Split {
        /// Position of the second pane.
        dir: crate::SplitDir,
        /// Fraction belonging to the first pane.
        ratio: f32,
    },
}

/// Validate all tabs before opening any. A split contributes its ratio, a pane contributes
/// None. The flat format has no references that could form cycles.
pub fn valid_template_shape(nodes: impl IntoIterator<Item = Option<f32>>) -> bool {
    let mut pending = Vec::new();
    let mut panes = 0;
    for item in nodes {
        let depth = pending.pop().unwrap_or(0);
        if let Some(ratio) = item {
            if !(crate::MIN_SPLIT_RATIO..=crate::MAX_SPLIT_RATIO).contains(&ratio)
                || depth >= crate::MAX_SPLIT_DEPTH
            {
                return false;
            }
            pending.extend([depth + 1; 2]);
        } else {
            panes += 1;
            if panes > crate::MAX_WORKSPACE_TERMINALS {
                return false;
            }
        }
    }
    panes > 0 && pending.is_empty()
}
