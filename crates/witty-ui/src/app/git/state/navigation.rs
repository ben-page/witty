//! Move between frozen history pages and the objects selected from them.

use super::super::review::{Detail, Intent, Location};
use super::{GitPageView, GitQuery, View};
use witty_protocol::review::{Comparison, explore, history};

impl Location {
    fn show(&mut self, query: explore::Request) {
        self.commit = Some(query.focus_oid().clone());
        self.detail = Some(Detail::Explore(Box::new(query)));
    }

    fn walk(&mut self, query: history::Request) {
        self.commit = None;
        self.filter.clear();
        self.page = Some(Box::new(query));
    }
}

impl View {
    pub fn inspect(&mut self, row: u32) {
        let Some(at) = self
            .board
            .as_ref()
            .and_then(|b| b.data.references.get(row as usize))
            .and_then(|r| r.oid.clone())
        else {
            return;
        };
        self.navigate(Intent::Inspect(at));
        self.review.here.page = None;
        self.review.here.filter.clear();
        self.review.page = None;
        self.history.clear_filter();
    }

    fn toggle_folder(&mut self, key: witty_protocol::review::PathKey, page: Option<u16>) {
        let branches = &mut self.review.paths.branches;
        let pending = self
            .pending
            .as_ref()
            .and_then(|(_, q)| branches.requested(q));
        if !branches.toggle(key, page) {
            self.notice = Some("Collapse another folder before expanding more.".into());
        }
        if pending.is_some_and(|k| !branches.waiting(k)) {
            self.pending = None;
        }
    }

    /// Only an explicit editor or refresh request needs sending immediately.
    /// Other navigation is resolved against the current board in `next_read`.
    pub fn navigate(&mut self, intent: Intent) -> Option<GitQuery> {
        if matches!(self.pending, Some((_, GitQuery::Refresh)))
            && matches!(
                intent,
                Intent::Editor { .. } | Intent::Trace { .. } | Intent::Blame { .. }
            )
        {
            self.queued = Some(intent);
            return None;
        }
        self.review.here.view = Some(self.page);
        self.review.here.filter.clone_from(&self.history.search);
        let previous = self.review.here.page.clone();
        let mut next = self.review.here.clone();
        next.detail = None;
        let going_back = matches!(intent, Intent::Back | Intent::Forward);
        let show_list = matches!(intent, Intent::History(_) | Intent::Trace { .. });
        match intent {
            Intent::ToggleFolder(key) => {
                self.toggle_folder(key, None);
                return None;
            }
            Intent::FolderPage(key, page) => {
                self.toggle_folder(key, Some(page));
                return None;
            }
            Intent::Refresh => return Some(GitQuery::Refresh),
            Intent::Editor { path, line } => {
                self.review.edit_line = line;
                return Some(GitQuery::Editor(path));
            }
            Intent::Mark(at) => {
                self.review.marked = (self.review.marked.as_ref() != Some(&at)).then_some(at);
                return None;
            }
            Intent::Back | Intent::Forward => {
                if !self.review.go(matches!(intent, Intent::Back)) {
                    return None;
                }
            }
            Intent::History(query) => next.walk(query),
            Intent::Trace { at, path, follow } => {
                next.walk(history::Request::trace(at, path, follow));
            }
            Intent::Inspect(oid) => next.commit = Some(oid),
            Intent::Explore(q) => next.show(q),
            Intent::Tree { at, folder } => next.show(explore::Request::tree(at, folder)),
            Intent::Files(range) => next.show(explore::Request::files(range)),
            Intent::Blame { at, path } => next.show(explore::Request::blame(at, &path)),
            Intent::Blob { at, path } => next.show(explore::Request::blob(at, &path)),
            Intent::Patch {
                range,
                path,
                original,
            } => {
                next.commit = Some(range.to.clone());
                next.detail = Some(Detail::Compare {
                    range,
                    path: Some(path),
                    original,
                });
            }
            Intent::Range(range) => {
                next.commit = Some(range.to.clone());
                next.detail = Some(Detail::Compare {
                    range,
                    path: None,
                    original: None,
                });
            }
            Intent::Compare { to, merge_base } => {
                let from = Some(self.review.marked.clone()?);
                next.commit = Some(to.clone());
                next.detail = Some(Detail::Compare {
                    range: Comparison {
                        from,
                        to,
                        merge_base,
                    },
                    path: None,
                    original: None,
                });
            }
        }
        if !going_back {
            next.view = Some(
                if self.page == GitPageView::Browser
                    && matches!(next.detail, Some(Detail::Explore(_)))
                {
                    GitPageView::Browser
                } else {
                    GitPageView::History
                },
            );
            self.review.visit(next);
        }
        self.apply_location(previous.as_deref(), show_list, going_back);
        None
    }

    fn apply_location(
        &mut self,
        previous: Option<&history::Request>,
        show_list: bool,
        going_back: bool,
    ) {
        self.switch(self.review.here.view.unwrap_or(GitPageView::History));
        self.cancel_detail();
        self.clear_patch();
        self.viewer.reset_target();
        self.review.retain_listing();
        self.error = None;
        if self.review.here.page.as_deref() != previous {
            self.review.page = None;
            self.history.clear_filter();
        }
        self.history.search.clone_from(&self.review.here.filter);
        self.load_preview = true;
        self.reveal = true;
        self.compact_patch = !show_list && (!going_back || self.review.here.detail.is_some());
    }
}

/// A status click can arrive during the automatic refresh. Rebind it only when
/// the same worktree and file still appear, and the requested commit is current.
fn rebind(
    intent: &mut Intent,
    old: &super::GitSnapshot,
    generation: u64,
    new: &super::GitSnapshot,
    id: u64,
) -> Option<()> {
    use witty_protocol::review::PathKey;
    let key = match intent {
        Intent::Editor { path, .. } => path,
        Intent::Trace { at, path, .. } | Intent::Blame { at, path }
            if new.head.as_ref() == Some(at) =>
        {
            &mut path.key
        }
        _ => return None,
    };
    if key.request != generation || new.root != old.root {
        return None;
    }
    let (row, original) = key.status_row();
    let prior = old.files.get(row)?;
    let (row, _) = (0_u32..)
        .zip(new.files.iter())
        .find(|(_, f)| f.path == prior.path && (!original || f.original == prior.original))?;
    *key = PathKey::status(id, row, original);
    Some(())
}

impl View {
    pub(super) fn remap_queued(&mut self, id: u64, data: &super::GitSnapshot) {
        let Some(mut intent) = self.queued.take() else {
            return;
        };
        if let Some(board) = &self.board
            && rebind(&mut intent, &board.data, self.generation, data, id).is_some()
        {
            self.queued = Some(intent);
        } else {
            self.notice = Some("This selection changed during refresh. Select it again.".into());
        }
    }
}
