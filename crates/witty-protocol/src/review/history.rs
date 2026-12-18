//! Window selectors and bounded, precomputed history rows. The `tests` cover selector lifetime.

use super::{NamedPath, Oid, Publication, Selections};
use crate::{GitCommit, WireText, WireVec};
use serde::{Deserialize, Serialize};
use witty_core::git::{
    Failure, MAX_COMMITS, MAX_PATH, Snapshot,
    history::{self as core, MAX_LANES, MAX_TERM},
};

/// Literal predicates for a server-side search.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Filter {
    /// Author name or email.
    pub author: WireText<MAX_TERM>,
    /// Phrase from subject or body.
    pub message: WireText<MAX_TERM>,
    /// First UTC committer day, inclusive.
    pub since: WireText<10>,
    /// Last UTC committer day, inclusive.
    pub until: WireText<10>,
    /// Object ID prefix.
    pub object: Oid,
    /// Literal repository-relative path typed in the search form.
    pub literal: WireText<MAX_PATH>,
    /// Path selected in a published list, disjoint from a typed path.
    pub path: Option<NamedPath>,
    /// Follow renames in the history of a single file.
    pub follow: bool,
}

/// One page of the current snapshot's frozen history.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    /// Results preceding this page.
    pub offset: u32,
    /// Previously published commit to start from, or all frozen refs.
    pub at: Option<Oid>,
    /// Search fields retained for navigation.
    pub filter: Box<Filter>,
}

impl Request {
    /// Show the first page across all captured refs.
    #[must_use]
    pub fn first() -> Self {
        Self::default()
    }

    /// Show history starting at one previously selected tip.
    #[must_use]
    pub fn branch(at: Oid) -> Self {
        Self {
            at: Some(at),
            ..Self::first()
        }
    }

    /// Show the history of an exact file or directory.
    #[must_use]
    pub fn trace(at: Oid, path: NamedPath, follow: bool) -> Self {
        let mut q = Self::branch(at);
        q.filter.path = Some(path);
        q.filter.follow = follow;
        q
    }

    /// Bind this request to the current board's immutable tips.
    ///
    /// # Errors
    /// Reject expired selections, malformed search fields and out-of-range pages.
    pub fn resolve(
        &self,
        a: &impl Selections,
        walk: &core::Walk,
    ) -> Result<core::Request, Failure> {
        let f = &self.filter;
        let filter = core::Filter {
            author: f.author.to_string(),
            message: f.message.to_string(),
            since: f.since.to_string(),
            until: f.until.to_string(),
            object: f.object.to_string(),
            literal: f.literal.to_string(),
            path: f.path.as_ref().map(|path| a.path(path.key)).transpose()?,
            follow: f.follow,
        };
        if self.offset >= core::MAX_RESULTS || !filter.valid() {
            return Err(Failure::Invalid);
        }
        Ok(core::Request {
            walk: walk.clone(),
            offset: self.offset,
            at: self.at.as_ref().map(|id| a.oid(id)).transpose()?,
            filter: Box::new(filter),
        })
    }
}

/// One commit dot and the edges that reach the rows above and below it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lane {
    /// Column of the commit dot.
    pub column: u8,
    /// Colour of the commit dot.
    pub color: u8,
    /// Incoming colours in column order.
    pub incoming: WireVec<u8, MAX_LANES>,
    /// Outgoing edges as (source column, destination column, colour).
    pub outgoing: WireVec<(u8, u8, u8), { 2 * MAX_LANES }>,
}

/// No commit payload is repeated in the graph.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Graph {
    /// Geometry in commit order, omitted for a filtered list.
    pub lanes: WireVec<Lane, MAX_COMMITS>,
    /// Number of columns used on this page.
    pub width: u8,
    /// Some edges exceeded the layout budget.
    pub overflow: bool,
    /// The repository has a shallow boundary.
    pub shallow: bool,
}

impl Graph {
    /// Carry the initial page's layout alongside the existing status snapshot.
    #[must_use]
    pub fn initial(s: &Snapshot) -> Self {
        Self::from(&s.walk)
    }
}

impl From<&core::Walk> for Graph {
    fn from(walk: &core::Walk) -> Self {
        let graph = &walk.graph;
        let rows = graph.lanes.iter().map(|lane| Lane {
            column: lane.column,
            color: lane.color,
            incoming: WireVec::cut(lane.incoming.clone()),
            outgoing: WireVec::cut(lane.outgoing.clone()),
        });
        Self {
            lanes: WireVec::cut(rows.collect()),
            width: graph.width,
            overflow: graph.overflow,
            shallow: walk.tips.shallow,
        }
    }
}

/// History reply scoped to one board generation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    /// Replayable search and offset with fresh selectors.
    pub request: Request,
    /// Commits in topological order.
    pub commits: WireVec<GitCommit, MAX_COMMITS>,
    /// Geometry for the displayed rows.
    pub graph: Graph,
    /// Older results can be requested.
    pub more_commits: bool,
    /// A refresh would use new tips.
    pub moved: bool,
    /// The read reached a limit.
    pub incomplete: bool,
}

impl Page {
    /// Publish selectable commit and parent IDs and renew any file handle.
    pub fn publish(page: &core::Page, p: &mut Publication) -> Self {
        let f = &page.filter;
        let request = Request {
            at: page.at.as_deref().map(|id| p.oid(id)),
            offset: page.offset,
            filter: Box::new(Filter {
                author: WireText::cut(&f.author),
                message: WireText::cut(&f.message),
                since: WireText::cut(&f.since),
                until: WireText::cut(&f.until),
                object: WireText::cut(&f.object),
                literal: WireText::cut(&f.literal),
                path: f.path.as_deref().map(|path| p.path(path)),
                follow: f.follow,
            }),
        };
        let commits = page.commits.iter().map(|c| {
            let row = GitCommit::from(c);
            p.oid(&row.oid);
            for id in &row.parents {
                p.oid(id);
            }
            row
        });
        Self {
            request,
            commits: WireVec::cut(commits.collect()),
            graph: Graph::from(&page.walk),
            more_commits: page.more_commits,
            moved: page.moved,
            incomplete: page.incomplete,
        }
    }
}

#[cfg(test)]
mod tests;
