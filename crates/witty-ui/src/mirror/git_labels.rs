//! Keep only lightweight, last-seen Git details when leaving a workspace.
//! A tab can switch worktrees while another window has the workspace.
use crate::tabs::GitDetails;
use std::collections::{HashMap, VecDeque};
use witty_protocol::{TabContentView, TabId, WirePath, WorkspaceId, WorkspaceView};

struct Saved {
    workspace: WorkspaceId,
    tab: TabId,
    folder: WirePath,
    details: GitDetails,
}

#[derive(Default)]
pub(super) struct Previous(VecDeque<Saved>);

fn folder(ws: &WorkspaceView, id: TabId) -> Option<&WirePath> {
    let tab = ws.tabs.iter().find(|t| t.id == id)?;
    match &tab.content {
        TabContentView::Git { folder, .. } => folder.as_ref(),
        TabContentView::Terminals { .. } => None,
    }
}

impl Previous {
    pub(super) fn reconcile(
        &mut self,
        current: &mut HashMap<TabId, GitDetails>,
        previous: Option<&WorkspaceView>,
        next: &WorkspaceView,
    ) {
        let Some(old) = previous else { return };
        if old.id == next.id {
            current.retain(|id, _| folder(old, *id).is_some_and(|f| Some(f) == folder(next, *id)));
            return;
        }
        for (tab, details) in current.drain() {
            if let Some(path) = folder(old, tab) {
                self.0.push_back(Saved {
                    workspace: old.id,
                    tab,
                    folder: path.clone(),
                    details,
                });
            }
        }
        // Restore before eviction so even two full workspaces can alternate.
        let mut i = 0;
        while i < self.0.len() {
            if self.0[i].workspace != next.id {
                i += 1;
            } else if let Some(saved) = self.0.remove(i)
                && folder(next, saved.tab) == Some(&saved.folder)
            {
                current.insert(saved.tab, saved.details);
            }
        }
        while self.0.len() > witty_core::MAX_GIT_TABS {
            self.0.pop_front();
        }
    }
}
