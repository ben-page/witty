//! Navigation shared by the graph, tree, diff and blame. The `tests` cover restoration.

use witty_protocol::review::{Comparison, NamedPath, Oid, PathKey, explore, history};

#[cfg(test)]
mod tests;

pub(super) enum Intent {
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
    pub working: bool,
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
    pub marked: Option<Oid>,
    pub moved: bool,
    /// A ref check ran in place of a status refresh while browsing history.
    pub status_due: bool,
    pub edit_line: Option<u32>,
    pub editor: Option<(String, Option<u32>)>,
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
