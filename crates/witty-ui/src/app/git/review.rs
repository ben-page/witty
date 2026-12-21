//! Navigation shared by the graph, tree, diff and blame. The `tests` cover restoration.
//! The `refresh` module restores selections from fresh repository snapshots.

use witty_protocol::review::{Comparison, NamedPath, Oid, PathKey, explore, history};

mod refresh;

#[cfg(test)]
mod tests;

pub(super) enum Intent {
    /// Open or close a branch without navigating away from the current selection.
    ToggleFolder(PathKey),
    FolderPage(PathKey, u16),
    History(history::Request),
    Inspect(Oid),
    Tree {
        at: Oid,
        folder: Option<NamedPath>,
    },
    Files(Comparison),
    Range(Comparison),
    Patch {
        range: Comparison,
        path: NamedPath,
        original: Option<NamedPath>,
    },
    Trace {
        at: Oid,
        path: NamedPath,
        follow: bool,
    },
    Blame {
        at: Oid,
        path: NamedPath,
    },
    Blob {
        at: Oid,
        path: NamedPath,
    },
    Explore(explore::Request),
    Editor {
        path: PathKey,
        line: Option<u32>,
    },
    Mark(Oid),
    Compare {
        to: Oid,
        merge_base: bool,
    },
    Back,
    Forward,
    Refresh,
}

use super::explore::Branches;
use std::collections::VecDeque;
use std::sync::Arc;

/// The requested selection, independent of which replies have arrived.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Location {
    /// The page to restore when returning from history or blame.
    pub view: Option<witty_protocol::GitPageView>,
    pub page: Option<Box<history::Request>>,
    pub commit: Option<Oid>,
    pub filter: String,
    pub detail: Option<Detail>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Detail {
    Explore(Box<explore::Request>),
    Compare {
        range: Comparison,
        path: Option<NamedPath>,
        original: Option<NamedPath>,
    },
}

/// A file and its directory rows must use the same published path handles.
/// Share only directory pages across the bounded history, never file contents or patches.
struct Visit {
    location: Location,
    tree: Option<(Arc<explore::Page>, Branches)>,
}

#[derive(Default)]
pub(super) struct Review {
    pub here: Location,
    pub page: Option<Box<history::Page>>,
    pub explorer: Option<Arc<explore::Page>>,
    /// Keep just the source list while its selected path is being previewed.
    pub listing: Option<Arc<explore::Page>>,
    pub paths: super::explore::Lists,
    pub list_id: u64,
    pub marked: Option<Oid>,
    pub moved: bool,
    /// A ref check ran in place of a status refresh while browsing history.
    pub status_due: bool,
    pub edit_line: Option<u32>,
    pub editor: Option<(String, Option<u32>)>,
    pub folder: Option<witty_protocol::WirePath>,
    restore: refresh::Restore,
    back: VecDeque<Visit>,
    forward: Vec<Visit>,
}

impl Review {
    fn replace(&mut self, next: Location) -> Visit {
        let tree = self
            .listing
            .as_ref()
            .or(self.explorer.as_ref())
            .filter(|p| matches!(p.as_ref(), explore::Page::Tree(_)))
            .map(|root| (Arc::clone(root), self.paths.branches.snapshot()));
        Visit {
            location: std::mem::replace(&mut self.here, next),
            tree,
        }
    }

    pub fn visit(&mut self, next: Location) {
        self.restore = refresh::Restore::default();
        if next != self.here {
            if self.back.len() == 12 {
                self.back.pop_front();
            }
            let prior = self.replace(next);
            self.back.push_back(prior);
            self.forward.clear();
        }
        self.retain_listing();
    }

    pub fn can_go(&self, back: bool) -> bool {
        if back {
            !self.back.is_empty()
        } else {
            !self.forward.is_empty()
        }
    }

    pub fn go(&mut self, back: bool) -> bool {
        let Some(visit) = (if back {
            self.back.pop_back()
        } else {
            self.forward.pop()
        }) else {
            return false;
        };
        self.restore = refresh::Restore::default();
        let prior = self.replace(visit.location);
        if back {
            self.forward.push(prior);
        } else {
            self.back.push_back(prior);
        }
        if let Some((root, branches)) = visit.tree {
            self.paths.branches = branches;
            if matches!(&self.here.detail, Some(Detail::Explore(q)) if matches!(q.as_ref(), explore::Request::Tree { .. }))
            {
                self.explorer = Some(root);
                self.listing = None;
            } else {
                self.listing = Some(root);
                self.explorer = None;
            }
        } else {
            self.retain_listing();
        }
        true
    }

    /// History pages and published paths are scoped to one snapshot. Keep a
    /// commit identity for the next board, but discard all old path handles.
    pub fn reset(&mut self) {
        let inspector = self.inspector();
        let commit = self.here.commit.take();
        let filter = std::mem::take(&mut self.here.filter);
        *self = Self::default();
        self.here.detail = commit.clone().and_then(|at| inspector.detail(at));
        self.here.commit = commit;
        self.here.filter = filter;
    }

    pub fn active(&self) -> bool {
        self.here.page.is_some() || self.here.detail.is_some()
    }
}

impl Review {
    pub fn has_tree_for(&self, query: &witty_protocol::GitQuery) -> bool {
        matches!(query, witty_protocol::GitQuery::Explore(q) if matches!(q.as_ref(), explore::Request::Tree { .. }))
            && matches!(self.explorer.as_deref(), Some(explore::Page::Tree(_)))
    }

    fn retain_listing(&mut self) {
        use explore::{Page, Request};
        let origin = self
            .explorer
            .take()
            .filter(|p| !matches!(**p, Page::Content(_)))
            .or_else(|| self.listing.take());
        self.listing = origin.filter(|list| match (list.as_ref(), &self.here.detail) {
            (
                Page::Files(files),
                Some(Detail::Compare {
                    range,
                    path: Some(path),
                    ..
                }),
            ) => *range == files.range && files.changes.iter().any(|ch| ch.path.key == path.key),
            (Page::Tree(tree), Some(Detail::Explore(q))) => {
                matches!(q.as_ref(), Request::Content { at, path, .. }
                    if *at == tree.at && self.paths.branches.name(tree, *path).is_some())
            }
            _ => false,
        });
        if !matches!(self.listing.as_deref(), Some(Page::Tree(_))) {
            self.paths.branches.clear();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Inspector {
    Commit,
    Changes,
    Tree,
}

impl Review {
    /// Both the changed-files list and a path opened from it represent the same pair.
    pub fn pair(&self) -> Option<(&Oid, &Oid)> {
        let range = match self.here.detail.as_ref()? {
            Detail::Explore(q) => {
                let explore::Request::Files { range, .. } = q.as_ref() else {
                    return None;
                };
                range
            }
            Detail::Compare {
                range,
                path: Some(_),
                ..
            } => range,
            Detail::Compare { path: None, .. } => return None,
        };
        if range.merge_base {
            return None;
        }
        Some((range.from.as_ref()?, &range.to))
    }

    pub fn inspector(&self) -> Inspector {
        use explore::Request;
        match &self.here.detail {
            Some(Detail::Explore(q)) => match q.as_ref() {
                Request::Files { .. } => Inspector::Changes,
                _ => Inspector::Tree,
            },
            Some(Detail::Compare { path: Some(_), .. }) => Inspector::Changes,
            _ => Inspector::Commit,
        }
    }
}

impl Inspector {
    pub fn open(self, at: Oid) -> Intent {
        match self {
            Self::Commit => Intent::Inspect(at),
            Self::Changes => Intent::Files(Comparison::commit(at)),
            Self::Tree => Intent::Tree { at, folder: None },
        }
    }
}
