//! Resolve an immutable location to the current generation's row, or to a published commit.

use super::super::review::Detail;
use super::{GitPageView, GitQuery, Group, View};
use witty_protocol::review::{Comparison, Options, Patch};

impl View {
    pub fn selected(&self) -> Option<GitQuery> {
        let b = self.board.as_ref()?;
        let here = &self.review.here;
        if matches!(self.page, GitPageView::Changes | GitPageView::Auto) {
            return b
                .changes
                .iter()
                .find(|c| {
                    self.file.as_ref().is_some_and(|(path, staged)| {
                        *staged == (c.group == Group::Staged)
                            && b.data.files[c.row as usize].path.as_str() == path
                    })
                })
                // Staging or unstaging can move the same file to the other group.
                .or_else(|| {
                    let (path, _) = self.file.as_ref()?;
                    b.changes
                        .iter()
                        .find(|c| b.data.files[c.row as usize].path.as_str() == path)
                })
                .or_else(|| b.changes.first())
                .map(super::Change::query);
        }
        if let Some(request) = &here.page
            && self.review.page.is_none()
        {
            return Some(GitQuery::History(request.clone()));
        }
        if let Some(detail) = &here.detail {
            return match detail {
                Detail::Explore(request) => Some(GitQuery::Explore(request.clone())),
                Detail::Compare {
                    range,
                    path,
                    original,
                } => Some(GitQuery::Compare(Box::new(Patch {
                    range: range.clone(),
                    path: path.as_ref().map(|n| n.key),
                    original: original.as_ref().map(|n| n.key),
                    options: Options::default(),
                }))),
            };
        }
        let oid = if here.page.is_some() {
            here.commit.as_ref()?
        } else if let Some(id) = here.commit.as_ref().or(b.data.head.as_ref()) {
            id
        } else {
            return (!b.data.commits.is_empty()).then_some(GitQuery::Commit(0));
        };
        if let Some((i, _)) = (0_u32..)
            .zip(b.data.commits.iter())
            .find(|(_, c)| c.oid == *oid)
        {
            return Some(GitQuery::Commit(i));
        }
        if let Some((i, _)) = (0_u32..)
            .zip(b.data.references.iter())
            .find(|(_, r)| r.oid.as_ref() == Some(oid))
        {
            return Some(GitQuery::Reference(i));
        }
        Some(GitQuery::Compare(Box::new(Patch {
            range: Comparison::commit(oid.clone()),
            ..Patch::default()
        })))
    }

    /// Keep list selection independent of presentation options. A change of
    /// options only re-reads a patch and leaves the originating graph in place.
    pub fn configured(&self, mut q: GitQuery) -> GitQuery {
        if let GitQuery::Explore(request) = &mut q
            && let witty_protocol::review::explore::Request::Tree { sort, .. } = request.as_mut()
        {
            *sort = self.review.paths.branches.sort();
        }
        let options: Options = self.viewer.options().into();
        if options == Options::default() {
            return q;
        }
        match &mut q {
            GitQuery::File { row, staged } => {
                return GitQuery::Working {
                    row: *row,
                    staged: *staged,
                    options,
                };
            }
            GitQuery::Compare(patch) => patch.options = options,
            GitQuery::Commit(_) | GitQuery::Reference(_) => {
                if let Some(oid) = &self.review.here.commit {
                    return GitQuery::Compare(Box::new(Patch {
                        range: Comparison::commit(oid.clone()),
                        options,
                        ..Patch::default()
                    }));
                }
            }
            _ => {}
        }
        q
    }

    /// Only the same selection can retain its preview across a refresh.
    pub fn choose(&mut self, query: &GitQuery) {
        let Some(b) = &self.board else { return };
        match *query {
            GitQuery::File { row, staged } | GitQuery::Working { row, staged, .. } => {
                let Some(file) = b.data.files.get(row as usize) else {
                    return;
                };
                if self
                    .file
                    .as_ref()
                    .is_some_and(|(path, index)| path == file.path.as_str() && *index == staged)
                {
                    return;
                }
                self.file = Some((file.path.to_string(), staged));
            }
            GitQuery::Commit(row) | GitQuery::Reference(row) => {
                let oid = if matches!(query, GitQuery::Commit(_)) {
                    b.data.commits.get(row as usize).map(|c| &c.oid)
                } else {
                    b.data
                        .references
                        .get(row as usize)
                        .and_then(|r| r.oid.as_ref())
                };
                let Some(id) = oid else {
                    return;
                };
                if self.review.here.commit.as_ref() == Some(id) {
                    return;
                }
                self.review.here.commit = Some(id.clone());
            }
            _ => return,
        }
        self.viewer.reset_target();
        self.clear_patch();
    }
}
