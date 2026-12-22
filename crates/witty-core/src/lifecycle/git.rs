//! Git tabs have no terminal lifecycle.

use super::{Effect, Model};
use crate::{GitPage, GitTab, MAX_GIT_TABS, Tab, TabContent, TabId, WorkspaceId};

impl Model {
    /// Opens beside the active tab or focuses this workspace's existing view of the folder.
    /// `another` requests a separate view. The hint about the originating terminal grants no access.
    pub fn open_git(&mut self, ws: WorkspaceId, target: GitTab, another: bool) -> Vec<Effect> {
        checked!(self, {
            let Some(wk) = self.workspaces.get_mut(&ws) else {
                return Vec::new();
            };
            if target
                .folder
                .as_deref()
                .is_some_and(|p| !crate::git::valid_folder(p))
            {
                return Vec::new();
            }
            let target = GitTab {
                folder: target.folder.map(crate::git::folder_key),
                ..target
            };
            let same_view =
                |g: &GitTab| (g.page == GitPage::Browser) == (target.page == GitPage::Browser);
            let existing = wk.tabs.iter().position(|tab| {
                tab.git()
                    .is_some_and(|git| same_view(git) && git.folder == target.folder)
            });
            if !another && let Some(i) = existing {
                wk.active_tab = i;
                if let TabContent::Git(git) = &mut wk.tabs[i].content
                    && target.source.is_some()
                {
                    git.source = target.source;
                }
            } else if !another
                && let Some(tab) = wk.tabs.get_mut(wk.active_tab)
                && tab
                    .git()
                    .is_some_and(|g| same_view(g) && g.folder.is_none())
            {
                tab.content = TabContent::Git(target);
            } else {
                if wk.git_count() >= MAX_GIT_TABS {
                    return vec![Effect::GitTabsFull(ws)];
                }
                let tab = Tab {
                    layers: Vec::new(),
                    id: self.ids.next(),
                    content: TabContent::Git(target),
                    custom_title: None,
                };
                wk.active_tab += 1;
                wk.tabs.insert(wk.active_tab, tab);
            }
            vec![Effect::WorkspaceChanged(ws)]
        })
    }

    /// Select a linked checkout in the invoking tab, even if a second tab already
    /// shows it. The page, title and original return terminal belong to the tab.
    pub fn switch_git_worktree(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        folder: String,
    ) -> Vec<Effect> {
        checked!(self, {
            if !crate::git::valid_folder(&folder) {
                return Vec::new();
            }
            let folder = crate::git::folder_key(folder);
            if let Some(wk) = self.workspaces.get_mut(&ws)
                && let Some(active) = wk.tabs.get_mut(wk.active_tab)
                && active.id == tab
                && let TabContent::Git(git) = &mut active.content
                && let Some(current) = &mut git.folder
                && *current != folder
            {
                *current = folder;
                return vec![Effect::WorkspaceChanged(ws)];
            }
            Vec::new()
        })
    }

    /// Saves the selected page, ignoring stale changes and terminal tabs.
    pub fn set_git_page(&mut self, ws: WorkspaceId, tab: TabId, page: GitPage) -> Vec<Effect> {
        checked!(self, {
            if let Some(wk) = self.workspaces.get_mut(&ws)
                && let Some(active) = wk.tabs.get_mut(wk.active_tab)
                && active.id == tab
                && let TabContent::Git(git) = &mut active.content
                && git.page != page
            {
                git.page = page;
                return vec![Effect::WorkspaceChanged(ws)];
            }
            Vec::new()
        })
    }
}

#[cfg(test)]
mod tests;
