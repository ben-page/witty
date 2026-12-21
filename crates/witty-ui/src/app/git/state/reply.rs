//! Apply a checked read to its selection. A new snapshot invalidates the old patch ID.
use super::super::prepare;
use super::{Board, GitAnswer, GitPageView, GitQuery, View};
impl View {
    pub fn receive(&mut self, id: u64, query: &GitQuery, answer: GitAnswer) {
        self.checked = true;
        match answer {
            GitAnswer::Approval(recent) => {
                // The picker still has focus. Recheck approvals made in another tab
                // or window on a real return, never in a loop while waiting.
                let focused = self.focused;
                self.leave();
                self.focused = focused;
                self.authorized = false;
                self.generation = 0;
                self.repositories = recent.into_iter().collect();
                if matches!(query, GitQuery::Forget) {
                    self.linked.clear();
                    self.recent = witty_core::git::WorktreePins::default();
                }
            }
            GitAnswer::Snapshot(data) => self.snapshot(id, data),
            GitAnswer::Preview { text, truncated } => {
                self.patch(id, query, text.into_string(), truncated);
            }
            GitAnswer::Expanded { text, truncated } => {
                self.patch(id, query, text.into_string(), truncated);
            }
            GitAnswer::History(page) => {
                let Some(board) = &self.board else { return };
                self.reveal = self.review.history(page, &board.data);
                self.history.received();
                self.load_preview = true;
            }
            GitAnswer::Explore(page) => {
                self.load_preview = self.review.explore(id, query, page);
            }
            GitAnswer::Moved(moved) => {
                self.review.status_due = true;
                self.review.moved |= moved;
            }
            GitAnswer::Editor(path) => {
                if matches!(query, GitQuery::Editor(_)) {
                    self.review.editor = Some((path.into_string(), self.review.edit_line.take()));
                }
            }
            GitAnswer::Error { message, reconnect } => {
                self.queued = None;
                if !reconnect && matches!(query, GitQuery::Editor(_)) {
                    self.notice = Some(message.into_string());
                    return;
                }
                self.clear_patch();
                self.refresh_at = self.pending_until;
                if self.error.is_none()
                    && (!matches!(query, GitQuery::Refresh | GitQuery::CheckWalk) || reconnect)
                {
                    self.notice = Some(message.to_string());
                }
                self.error = Some(message.into_string());
                if reconnect || matches!(query, GitQuery::Approve(_)) {
                    if let Some(path) = self.folder.as_deref() {
                        self.recent.forget(path);
                    }
                    self.authorized = false;
                    self.leave();
                }
            }
        }
    }

    fn patch(&mut self, id: u64, query: &GitQuery, text: String, truncated: bool) {
        // Selection changes already clear the preview. Keep a matching diff on screen,
        // but never apply its line numbers to the replacement patch.
        self.patch_id = None;
        self.preparing_id =
            matches!(query, GitQuery::File { .. } | GitQuery::Working { .. }).then_some(id);
        self.preparing = Some(prepare::Work::Waiting(text, truncated));
    }
    fn snapshot(&mut self, id: u64, data: Box<super::GitSnapshot>) {
        if let Some(path) = self.folder.as_deref() {
            self.recent.remember(path, ());
        }
        self.authorized = true;
        self.linked = data
            .worktrees
            .iter()
            .filter(|w| !w.prunable)
            .map(|w| w.path.clone())
            .collect();
        self.remap_queued(id, &data);
        self.generation = id;
        self.patch_id = None;
        self.preparing_id = None;
        if self.page == GitPageView::Auto || (data.bare && self.page != GitPageView::Browser) {
            self.page = if data.files.is_empty() {
                GitPageView::History
            } else {
                GitPageView::Changes
            };
        }
        let keep_patch = self
            .review
            .refresh(&data, id, self.page == GitPageView::Browser);
        self.history.received();
        if !keep_patch && self.page != GitPageView::Changes {
            self.clear_patch();
            self.viewer.reset_target();
        }
        self.board = Some(Board::new(data));
        if let Some(q) = self.selected() {
            self.choose(&q);
            self.load_preview = self.preview.is_none() || matches!(q, GitQuery::File { .. });
        } else {
            self.clear_patch();
            self.load_preview = false;
        }
    }
}
