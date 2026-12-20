//! Follow the attached workspace, discarding stale reads across tab changes.
//! Reconcile only replies for the active checkout and request.

use super::{
    GitAnswer, GitQuery, GitSnapshot, GitUi, REFRESH_SECS, TabContentView, TabId, View,
    WorkspaceId, WorkspaceView,
};

impl GitUi {
    pub(in crate::app) fn browser_path(&self, id: TabId) -> Option<&str> {
        use witty_protocol::review::explore::Page;
        let review = &self.views.get(&id)?.review;
        match review.explorer.as_deref().or(review.listing.as_deref())? {
            Page::Content(file) => Some(&file.path.label),
            Page::Tree(tree) => tree.folder.as_ref().map(|folder| folder.label.as_str()),
            Page::Files(_) => None,
        }
    }

    /// The server may ignore a read during takeover. Drop the outstanding selection and fetch
    /// a fresh snapshot after an abort. An unanswered approval remains unapproved.
    pub(in crate::app) fn pause(&mut self) {
        for view in self.views.values_mut() {
            view.leave();
        }
    }

    pub(in crate::app) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(in crate::app) fn reconcile(&mut self, ws: &WorkspaceView) {
        self.reconcile_edits(ws);
        if self.workspace != Some(ws.id) {
            self.active = None;
            self.views.clear();
            self.workspace = Some(ws.id);
        }
        if !self.views.is_empty() {
            self.views.retain(|tab, v| {
                ws.tabs
                    .iter()
                    .find(|t| t.id == *tab)
                    .is_some_and(|t| v.reconcile(t))
            });
        }
        let active = ws
            .tabs
            .get(ws.active_tab as usize)
            .filter(|t| matches!(t.content, TabContentView::Git { .. }));
        let id = active.map(|t| t.id);
        if self.active != id {
            if let Some(old) = self.active.and_then(|i| self.views.get_mut(&i)) {
                old.hide();
            }
            self.active = id;
        }
        if let Some(tab) = active
            && let std::collections::hash_map::Entry::Vacant(entry) = self.views.entry(tab.id)
            && let Some(view) = View::new(tab)
        {
            entry.insert(view);
        }
        // A listed path is just a hint. Only Refresh is automatic. The server holds
        // the verified common directory, root and gitfile identities for this window.
        if let Some(tab) = id
            && let Some(target) = self.views.get(&tab)
            && !target.authorized
            && target.error.is_none()
            && let Some(path) = &target.folder
            && self.views.values().any(|v| v.linked.contains(path))
            && let Some(target) = self.views.get_mut(&tab)
        {
            target.authorized = true;
        }
    }

    /// Expiry follows the server's clock. A delayed notice cannot discard a newer snapshot.
    pub(in crate::app) fn expired(&mut self, ws: WorkspaceId, tab: TabId, generation: u64) {
        if self.workspace == Some(ws)
            && let Some(view) = self.views.get_mut(&tab)
            && view.generation == generation
            && view.board.is_some()
        {
            view.leave();
        }
    }

    /// A short burst should trigger one check, even on a busy checkout. Regular
    /// checks and manual refresh still cover missed events and unwatched paths.
    pub(in crate::app) fn changed(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        generation: u64,
        now: f64,
    ) -> bool {
        if self.workspace != Some(ws) {
            return false;
        }
        let Some(v) = self.views.get_mut(&tab) else {
            return false;
        };
        if v.generation != generation || v.board.is_none() || !v.authorized {
            return false;
        }
        let earliest = v.refresh_at - REFRESH_SECS + 1.;
        v.refresh_at = v.refresh_at.min((now + 0.25).max(earliest));
        // An inactive tab needs no repaint. Its deadline still advances for the return.
        self.active == Some(tab)
    }

    pub(in crate::app) fn result(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        id: u64,
        answer: GitAnswer,
    ) -> Option<&GitSnapshot> {
        if self.workspace == Some(ws)
            && self.active == Some(tab)
            && let Some(view) = self.views.get_mut(&tab)
            && let Some((_, query)) = view.pending.take_if(|(request, _)| *request == id)
        {
            let fresh = matches!(answer, GitAnswer::Snapshot(_));
            if matches!(query, GitQuery::Forget) && matches!(answer, GitAnswer::Approval(_))
                || matches!(
                    answer,
                    GitAnswer::Error {
                        reconnect: true,
                        ..
                    }
                )
            {
                for ((workspace, target, _), state) in &mut self.edits {
                    if *workspace == ws && *target == tab {
                        state.background = None;
                    }
                }
            }
            view.receive(id, &query, answer);
            if fresh {
                return Some(&view.board.as_ref()?.data);
            }
        }
        None
    }
}
