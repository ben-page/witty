//! Match outcomes to a tab and checkout, including when they finish off screen.
//! Closing a tab or window accounts for drafts in its other worktrees as well.
use super::super::{GitUi, review};
use witty_protocol::{TabId, WorkspaceId, write::Event};

impl GitUi {
    /// Only drop drafts once the server confirms a workspace has moved or ended.
    /// A parked workspace can return here. A truncated list is inconclusive.
    pub(in crate::app) fn retain_owned(
        &mut self,
        list: &[witty_protocol::WorkspaceSummary],
        owner: witty_protocol::WindowId,
    ) {
        self.edits.retain(|(id, _, _), _| {
            Some(*id) == self.workspace
                || match list.iter().find(|ws| ws.id == *id) {
                    Some(ws) => ws.owner.is_none_or(|window| window == owner),
                    None => list.len() >= witty_protocol::MAX_WORKSPACES,
                }
        });
    }

    /// Whether the affected views hold unsubmitted drafts or in-progress commands.
    pub(in crate::app) fn risks(&self, tabs: Option<&[TabId]>) -> (bool, bool) {
        self.risk_matching(|_, tab| tabs.is_none_or(|ids| ids.contains(&tab)))
    }
    pub(in crate::app) fn workspace_risks(&self, workspace: WorkspaceId) -> (bool, bool) {
        self.risk_matching(|ws, _| ws == workspace)
    }
    fn risk_matching(&self, include: impl Fn(WorkspaceId, TabId) -> bool) -> (bool, bool) {
        self.edits
            .iter()
            .filter(|((ws, tab, _), _)| include(*ws, *tab))
            .fold((false, false), |risk, (_, s)| {
                (risk.0 || s.dirty(), risk.1 || s.running)
            })
    }
    #[cfg(test)]
    pub(in crate::app) fn test_risks(&mut self, tab: TabId, dirty: bool, running: bool) {
        let key = (
            self.workspace.unwrap_or_default(),
            tab,
            self.views.get(&tab).and_then(|v| v.folder.clone()),
        );
        let mut state = super::State::default();
        if dirty {
            state.stage.test_draft();
        }
        state.running = running;
        self.edits.insert(key, state);
    }

    pub(in crate::app) fn event(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        request: u64,
        operation: u64,
        event: Event,
    ) {
        let Some(((_, _, folder), state)) = self
            .edits
            .iter_mut()
            .find(|((w, t, _), s)| *w == ws && *t == tab && s.request == Some(request))
        else {
            return;
        };
        let started_watch = matches!(&event, Event::Finished(out) if out.watch.is_some());
        if let Event::Details(witty_protocol::write::Details::Local(reply)) = &event
            && (state.operation == 0 || state.operation == operation)
            && let witty_protocol::write::local::Details::Folder(Some(path)) = reply.as_ref()
            && matches!(state.submit.as_ref(),Some(witty_protocol::write::Request::Local(req)) if matches!(req.as_ref(),witty_protocol::write::local::Request::Folder(_)))
            && self.workspace == Some(ws)
            && self.active == Some(tab)
            && let Some(view) = self.views.get_mut(&tab)
            && view.authorized
            && view.generation == state.generation
            && &view.folder == folder
            && let Some(board) = &view.board
            && witty_core::git::valid_folder(path)
            && std::path::Path::new(path.as_str()).starts_with(board.data.root.as_str())
        {
            view.review.folder = Some(path.clone());
        }
        let refresh = state.receive(operation, event);
        if refresh
            && self.workspace == Some(ws)
            && let Some(view) = self.views.get_mut(&tab)
            && &view.folder == folder
            && view.authorized
            && view.board.is_some()
        {
            view.pending = None;
            view.queued = Some(review::Intent::Refresh);
            view.error = None;
        }
        if started_watch && state.request.is_none() {
            // The server permits only one subscription per tab, even when the
            // user switches between linked checkouts in place.
            let watching = folder.clone();
            for ((w, t, f), other) in &mut self.edits {
                if *w == ws && *t == tab && *f != watching {
                    other.background = None;
                }
            }
        }
    }
}
