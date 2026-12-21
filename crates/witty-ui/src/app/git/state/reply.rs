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
                self.review.moved |= page.moved;
                if self.review.here.commit.is_none() {
                    self.review.here.commit = page.commits.first().map(|c| c.oid.clone());
                }
                self.review.here.page = Some(Box::new(page.request.clone()));
                self.review.page = Some(page);
                self.reveal = true;
                self.history.received();
                self.load_preview = true;
            }
            GitAnswer::Explore(page) => {
                use witty_protocol::review::explore::Page;
                let branches = &mut self.review.paths.branches;
                if let Some(key) = branches.requested(query)
                    && let Page::Tree(tree) = *page
                {
                    branches.insert(key, tree);
                    return;
                }
                if !matches!(*page, Page::Content(_)) {
                    branches.clear();
                    self.review.list_id = id;
                }
                if matches!(*page, Page::Tree(_)) && self.review.listing.is_some() {
                    // A sort change reloaded the root beside a file preview.
                    self.review.listing = Some(page.into());
                } else {
                    self.review.explorer = Some(page.into());
                }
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
        let refresh = self.review.active();
        self.review.reset();
        self.history.received();
        if refresh
            || self.review.here.commit.as_ref().is_some_and(|id| {
                !data.commits.iter().any(|c| c.oid == *id)
                    && !data.references.iter().any(|r| r.oid.as_ref() == Some(id))
            })
        {
            self.review.here.commit = None;
            self.clear_patch();
        }
        if self.page == GitPageView::Browser {
            self.review.here.commit = data
                .head
                .clone()
                .or_else(|| data.commits.first().map(|c| c.oid.clone()));
            self.review.here.detail = self.review.here.commit.clone().map(|at| {
                super::super::review::Detail::Explore(Box::new(
                    witty_protocol::review::explore::Request::tree(at, None),
                ))
            });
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
