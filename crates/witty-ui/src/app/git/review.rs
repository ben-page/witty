//! Navigation shared by the graph, tree, diff and blame. The `tests` cover restoration.

use witty_protocol::review::{Comparison, NamedPath, Oid, PathKey, explore, history};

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

use std::collections::VecDeque;

/// A navigation entry owns the selection, never a patch, tree, or graph page.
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

#[derive(Default)]
pub(super) struct Review {
    pub here: Location,
    pub page: Option<Box<history::Page>>,
    pub explorer: Option<Box<explore::Page>>,
    /// Keep just the source list while its selected path is being previewed.
    pub listing: Option<Box<explore::Page>>,
    pub paths: super::explore::Lists,
    pub list_id: u64,
    pub marked: Option<Oid>,
    pub moved: bool,
    /// A ref check ran in place of a status refresh while browsing history.
    pub status_due: bool,
    pub edit_line: Option<u32>,
    pub editor: Option<(String, Option<u32>)>,
    pub folder: Option<witty_protocol::WirePath>,
    back: VecDeque<Location>,
    forward: Vec<Location>,
}

impl Review {
    pub fn visit(&mut self, next: Location) {
        if next != self.here {
            if self.back.len() == 12 {
                self.back.pop_front();
            }
            self.back.push_back(std::mem::replace(&mut self.here, next));
            self.forward.clear();
        }
    }

    pub fn can_go(&self, back: bool) -> bool {
        if back {
            !self.back.is_empty()
        } else {
            !self.forward.is_empty()
        }
    }

    pub fn go(&mut self, back: bool) -> bool {
        if back {
            let Some(previous) = self.back.pop_back() else {
                return false;
            };
            self.forward
                .push(std::mem::replace(&mut self.here, previous));
        } else {
            let Some(next) = self.forward.pop() else {
                return false;
            };
            self.back.push_back(std::mem::replace(&mut self.here, next));
        }
        true
    }

    /// History pages and published paths are scoped to one snapshot. Keep a
    /// commit identity for the next board, but discard all old path handles.
    pub fn reset(&mut self) {
        let commit = self.here.commit.take();
        let filter = std::mem::take(&mut self.here.filter);
        *self = Self::default();
        self.here.commit = commit;
        self.here.filter = filter;
    }

    pub fn active(&self) -> bool {
        self.here.page.is_some() || self.here.detail.is_some()
    }
}

impl Review {
    pub fn retain_listing(&mut self) {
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
                    if *at == tree.at && self.paths.branches.contains(tree, *path))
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
