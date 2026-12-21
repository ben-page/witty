//! Rebuild the selected view from newly published IDs. A display name can identify
//! a row to reselect, but only the new row supplies a path handle for a read.
//! The `paths` module reopens folders and previews from replacement listings.

use super::{Comparison, Detail, Inspector, Location, Oid, Review, Visit, explore, history};
use explore::{Page, Request};
use witty_protocol::{GitCommit, GitSnapshot, review::PathKey};

mod paths;
use paths::Paths;

#[derive(Default)]
pub(super) struct Restore {
    // Older pages can publish commits missing from the initial snapshot. Wait for
    // the replacement page before making those IDs available for actions.
    page: Option<(Option<Oid>, Option<Detail>)>,
    paths: Paths,
}

fn published(rows: &[GitCommit], id: &Oid) -> bool {
    rows.iter().any(|c| c.oid == *id || c.parents.contains(id))
}

fn known(data: &GitSnapshot, id: &Oid) -> bool {
    data.head.as_ref() == Some(id)
        || published(&data.commits, id)
        || data.references.iter().any(|r| r.oid.as_ref() == Some(id))
}

// A path-scoped search may have come from Working Copy. The history reply
// published another handle for it, so match the name on either side of a rename.
fn renew_filter(request: &mut history::Request, data: &GitSnapshot, id: u64) -> bool {
    if request.at.as_ref().is_some_and(|at| !known(data, at)) {
        return false;
    }
    let Some(path) = &mut request.filter.path else {
        return true;
    };
    for (row, file) in (0_u32..).zip(&data.files) {
        let original = file.original.as_ref() == Some(&path.label);
        if original || file.path == path.label {
            path.key = PathKey::status(id, row, original);
            return true;
        }
    }
    false
}

impl Location {
    fn valid(&self, available: impl Fn(&Oid) -> bool) -> bool {
        if self.commit.as_ref().is_some_and(|id| !available(id)) {
            return false;
        }
        match &self.detail {
            None => true,
            Some(Detail::Compare {
                range,
                path,
                original,
            }) => path.is_none() && original.is_none() && range.from.as_ref().is_none_or(available),
            Some(Detail::Explore(q)) => match q.as_ref() {
                Request::Files { range, .. } => range.from.as_ref().is_none_or(available),
                Request::Tree { folder, .. } => folder.is_none(),
                Request::Content { .. } | Request::Parent { .. } => false,
            },
        }
    }
}

impl Visit {
    fn refresh(&mut self, data: &GitSnapshot, id: u64) -> bool {
        self.tree = None;
        self.location
            .page
            .as_deref_mut()
            .is_none_or(|q| renew_filter(q, data, id))
            && self.location.valid(|id| known(data, id))
    }
}

impl Inspector {
    pub(super) fn detail(self, at: Oid) -> Option<Detail> {
        Some(Detail::Explore(Box::new(match self {
            Self::Tree => Request::tree(at, None),
            Self::Changes => Request::files(Comparison::commit(at)),
            Self::Commit => return None,
        })))
    }
}

impl Review {
    /// Keep a patch only if it still represents exactly the same comparison.
    pub fn refresh(&mut self, data: &GitSnapshot, id: u64, browser: bool) -> bool {
        self.moved = false;
        self.status_due = false;
        self.page = None;
        self.back.retain_mut(|v| v.refresh(data, id));
        self.forward.retain_mut(|v| v.refresh(data, id));
        self.marked = self.marked.take().filter(|id| known(data, id));
        self.editor = None;
        self.edit_line = None;
        self.folder = None;

        if let Some((commit, detail)) = self.restore.page.take() {
            self.here.commit = commit;
            self.here.detail = detail;
        }
        self.prepare_paths();
        self.explorer = None;
        self.listing = None;
        self.paths.branches.clear();
        let head = || {
            data.head
                .clone()
                .or_else(|| data.commits.first().map(|c| c.oid.clone()))
        };
        if browser {
            self.here.page = None;
            self.here.commit = head();
            let page = match &self.here.detail {
                Some(Detail::Explore(q)) if let Request::Tree { page, .. } = **q => page,
                _ => 0,
            };
            self.here.detail = self.here.commit.clone().map(|at| {
                Detail::Explore(Box::new(Request::Tree {
                    at,
                    folder: None,
                    page,
                    sort: self.paths.branches.sort(),
                }))
            });
            return false;
        }
        if self
            .here
            .page
            .as_deref_mut()
            .is_some_and(|q| renew_filter(q, data, id))
        {
            self.restore.page = Some((self.here.commit.take(), self.here.detail.take()));
            return false;
        }
        self.here.page = None;
        if !self.here.valid(|id| known(data, id)) {
            self.fallback(|id| known(data, id), head());
            return false;
        }
        !matches!(self.here.detail, Some(Detail::Explore(_)))
    }

    fn fallback(&mut self, available: impl Fn(&Oid) -> bool, first: Option<Oid>) {
        let inspector = self.inspector();
        self.restore = Restore::default();
        self.here.commit = self.here.commit.take().filter(available).or(first);
        self.here.detail = self.here.commit.clone().and_then(|at| inspector.detail(at));
    }

    /// A refresh should not recenter the graph like a user-requested page jump.
    pub fn history(&mut self, page: Box<history::Page>, data: &GitSnapshot) -> bool {
        self.moved |= page.moved;
        let restore = self.restore.page.take();
        let reveal = restore.is_none();
        if let Some((commit, detail)) = restore {
            self.here.commit = commit;
            self.here.detail = detail;
            let available = |id: &Oid| published(&page.commits, id) || known(data, id);
            if !self.here.valid(available) {
                self.fallback(available, page.commits.first().map(|c| c.oid.clone()));
            }
        }
        if self.here.commit.is_none() {
            self.here.commit = page.commits.first().map(|c| c.oid.clone());
        }
        self.here.page = Some(Box::new(page.request.clone()));
        self.page = Some(page);
        reveal
    }
}
