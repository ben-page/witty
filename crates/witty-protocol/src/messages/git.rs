//! Git view controls. The workspace carries only navigation state.

use crate::review;
use crate::{LayoutNode, LayoutView, TabId, TerminalId, WirePath};
use serde::{Deserialize, Serialize};

/// Source for an explicit Open Git action.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum GitOpen {
    /// The server looks up the terminal's context in the named workspace.
    Terminal(TerminalId),
    /// A folder entered by the user or opened as an independent view.
    Folder(WirePath),
    /// Open the repository picker.
    Picker,
    /// A listed worktree or the last approved path when backing out of a switch.
    /// Reuse the active Git tab unless
    /// `another` requests a new tab immediately after it.
    Worktree {
        /// The tab that displayed this worktree.
        tab: TabId,
        /// Exact root from the displayed list, independent of ordering.
        path: WirePath,
    },
    /// Browse the repository of this terminal, or start a file browser at the picker.
    Browser(Option<TerminalId>),
    /// Browse a specific local repository in a file browser.
    BrowserFolder(WirePath),
}

/// Which page to display in a Git tab.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitPageView {
    /// Choose based on the first status.
    Auto,
    /// Working directory and index.
    Changes,
    /// Commit graph.
    History,
    /// A full-tab file tree at the current commit.
    Browser,
}

/// A terminal tab always has a focused pane. A Git tab never receives terminal input.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum TabContentView {
    /// Split tree with the focused leaf.
    Terminals {
        /// Layout of the terminal panes.
        layout: LayoutView,
        /// Focused terminal.
        focused: TerminalId,
    },
    /// A Git view. A folder identifies a candidate, never consent to run a command.
    Git {
        /// Local directory, absent in the picker.
        folder: Option<WirePath>,
        /// Preferred return terminal, if still a match.
        source: Option<TerminalId>,
        /// View chosen before switching away.
        page: GitPageView,
    },
}

impl Default for TabContentView {
    fn default() -> Self {
        Self::Terminals {
            layout: LayoutView::default(),
            focused: TerminalId::default(),
        }
    }
}

impl super::TabView {
    /// The terminal layout, absent for Git tabs.
    #[must_use]
    pub fn layout(&self) -> Option<&LayoutView> {
        match &self.content {
            TabContentView::Terminals { layout, .. } => Some(layout),
            TabContentView::Git { .. } => None,
        }
    }

    /// The terminal layout for local split-ratio edits.
    pub fn layout_mut(&mut self) -> Option<&mut LayoutView> {
        match &mut self.content {
            TabContentView::Terminals { layout, .. } => Some(layout),
            TabContentView::Git { .. } => None,
        }
    }

    /// Flat terminal tree in reading order, empty for Git tabs.
    #[must_use]
    pub fn nodes(&self) -> &[LayoutNode] {
        self.layout().map_or(&[], |l| l.nodes.as_slice())
    }

    /// The first pane in reading order, absent for Git tabs: the tab's title, icon and repo are its.
    #[must_use]
    pub fn first(&self) -> Option<TerminalId> {
        self.nodes().iter().find_map(|node| match node {
            LayoutNode::Leaf(t) => Some(*t),
            LayoutNode::Split { .. } => None,
        })
    }

    /// The currently focused pane, absent for Git tabs.
    #[must_use]
    pub fn focused(&self) -> Option<TerminalId> {
        match self.content {
            TabContentView::Terminals { focused, .. } => Some(focused),
            TabContentView::Git { .. } => None,
        }
    }
}

/// An explicit approval or a selection from this tab's last snapshot. A row number can only
/// select paths and commits returned by the server, never arbitrary arguments.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum GitQuery {
    /// Approve exactly the path displayed to the user. First snapshot only.
    Approve(WirePath),
    /// Refresh the same pinned target.
    Refresh,
    /// Compare a file with the index, or the index with HEAD.
    File {
        /// Zero-based row in the snapshot's files.
        row: u32,
        /// The index comparison.
        staged: bool,
    },
    /// Inspect a commit by row in the snapshot's graph.
    Commit(u32),
    /// Inspect a commit from a branch, tag or stash row, including off-page tips.
    Reference(u32),
    /// Request a page or search from frozen revision tips.
    History(Box<review::history::Request>),
    /// Poll for local ref movement without changing those tips.
    CheckWalk,
    /// Tree, changed file list, historical content or line attribution.
    Explore(Box<review::explore::Request>),
    /// Single commit, pair of commits or merge-base comparison.
    Compare(Box<review::Patch>),
    /// A working file with non-default preview settings.
    Working {
        /// Zero-based status row.
        row: u32,
        /// Compare the index against HEAD.
        staged: bool,
        /// Comparison options.
        options: review::Options,
    },
    /// Validate an explicit request to edit a working file.
    Editor(review::PathKey),
    /// Check prior approval without executing Git in an untrusted folder.
    Recall,
    /// Revoke trust for this repository and its linked checkouts.
    Forget,
}

use crate::{WireText, WireVec};
use witty_core::git::{MAX_COMMITS, MAX_FILES, MAX_PATCH, MAX_REFS, MAX_SUBMODULES, MAX_WORKTREES};

/// A response for one requesting window. It never becomes part of a workspace broadcast.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum GitAnswer {
    /// This request ID becomes the new generation for selections.
    Snapshot(Box<GitSnapshot>),
    /// A comparison, potentially cut to the preview budget.
    Preview {
        /// Plain text, never passed through the terminal.
        text: WireText<MAX_PATCH>,
        /// More content exists.
        truncated: bool,
    },
    /// A diagnostic without command output.
    Error {
        /// What failed.
        message: WireText<256>,
        /// New approval needed to proceed.
        reconnect: bool,
    },
    /// One bounded page of the frozen history.
    History(Box<review::history::Page>),
    /// Tree, changed paths, content or authorship.
    Explore(Box<review::explore::Page>),
    /// Revision tips moved since this snapshot was taken.
    Moved(bool),
    /// Checked absolute path of the working file the user chose.
    Editor(WirePath),
    /// Larger preview explicitly requested by the window.
    Expanded {
        /// Plain text returned for this selection.
        text: WireText<{ witty_core::git::MAX_EXPANDED_PATCH }>,
        /// A further size limit was reached.
        truncated: bool,
    },
    /// An unapproved target and recent folders for the picker.
    Approval(WireVec<WirePath, { witty_core::git::trust::RECENT }>),
}

/// A checkout with a Git operation waiting for the user.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitOperationView {
    /// Merge waiting for resolution or commit.
    Merge,
    /// Rebase stopped at a commit.
    Rebase,
    /// Cherry-pick waiting for resolution.
    CherryPick,
    /// Revert waiting for resolution.
    Revert,
}

/// A bounded board of status rows and one graph page. Exact path bytes remain server-side.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Repository, coverage and fetch flags are independent.
pub struct GitSnapshot {
    /// Auto-fetch settings for the common repository.
    #[serde(with = "crate::write::remote::WirePreferences")]
    pub fetch: crate::write::remote::Preferences,
    /// A failed settings load disables unattended work.
    pub fetch_unavailable: bool,
    /// Seconds since the last successful fetch during this attachment.
    pub fetch_age: Option<u64>,
    /// At least one automatic update failed and will be retried.
    pub fetch_failed: bool,
    /// Validated worktree or bare root.
    pub root: WirePath,
    /// Common Git directory, used to match the terminal repo tint.
    pub repo: WirePath,
    /// No index or working files.
    pub bare: bool,
    /// Operation detected in this worktree.
    pub operation: Option<GitOperationView>,
    /// Worktree-local recovery options after an interrupted operation or conflict.
    pub ongoing: Option<crate::write::integration::Ongoing>,
    /// Branch name or abbreviated detached commit.
    pub branch: WireText<1024>,
    /// Current commit, absent until the first commit.
    pub head: Option<WireText<64>>,
    /// Upstream name, ahead and behind counts.
    pub upstream: Option<(WireText<1024>, u64, u64)>,
    /// Configured upstream whose tracking ref is missing.
    pub gone: Option<WireText<1024>>,
    /// Status including untracked files.
    pub files: WireVec<GitFile, MAX_FILES>,
    /// Entries from the repository's worktree list.
    pub worktrees: WireVec<GitWorktree, MAX_WORKTREES>,
    /// Repository sidebar names, independent of graph paging.
    pub references: WireVec<GitReference, MAX_REFS>,
    /// Unapproved submodule folder candidates.
    pub submodules: WireVec<WirePath, MAX_SUBMODULES>,
    /// Graph page, newest first.
    pub commits: WireVec<GitCommit, MAX_COMMITS>,
    /// Layout calculated with the frozen walk in a reader worker.
    pub graph: review::history::Graph,
    /// Some records were omitted.
    pub incomplete: bool,
    /// Older history exists.
    pub more_commits: bool,
    /// Remote name and branch from each local remote-tracking HEAD, for display only.
    pub remote_heads: WireVec<(WireText<1024>, WireText<1024>), MAX_REFS>,
}

/// Display fields for a changed path.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GitFile {
    /// Index and worktree status bytes.
    pub xy: [u8; 2],
    /// Escaped name, never used as a path.
    pub path: WireText<16384>,
    /// Original name of a rename or copy.
    pub original: Option<WireText<16384>>,
    /// The path has unresolved stages.
    pub conflict: bool,
}

impl GitFile {
    /// Git can report a nested repository as one untracked directory, even in all-files mode.
    #[must_use]
    pub fn is_untracked_directory(&self) -> bool {
        self.xy == *b"??" && self.path.ends_with('/')
    }
}

/// Worktree sidebar entry.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GitWorktree {
    /// Folder to open.
    pub path: WirePath,
    /// Branch or abbreviated detached commit.
    pub branch: WireText<1024>,
    /// Folder missing.
    pub prunable: bool,
    /// Protected against pruning.
    pub locked: bool,
}

/// Repository sidebar entry.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct GitReference {
    /// Which list contains this entry.
    pub kind: GitRefKind,
    /// Display label only.
    pub name: WireText<1024>,
    /// Commit to locate in History, absent on a remote name or non-commit tag.
    pub oid: Option<WireText<64>>,
}

/// Which sidebar group a repository name belongs to.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum GitRefKind {
    /// Local branch.
    Branch,
    /// Remote without its URL.
    Remote,
    /// Remote-tracking branch.
    RemoteBranch,
    /// Annotated or lightweight tag.
    Tag,
    /// Stash reflog entry.
    Stash,
}

/// A history row, including the parents needed to draw the graph.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct GitCommit {
    /// Full object ID.
    pub oid: WireText<64>,
    /// Parent IDs, in commit order.
    pub parents: WireVec<WireText<64>, 32>,
    /// Author name.
    pub author: WireText<512>,
    /// Author date and offset.
    pub date: WireText<64>,
    /// Short message.
    pub subject: WireText<1024>,
    /// Branch and tag decorations.
    pub refs: WireText<2048>,
}
