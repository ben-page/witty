//! Frozen revision tips and server-side layout for one page of Git history.
//! A saved frontier carries only unfinished parent edges. The `tests` cover page boundaries.

use super::{Commit, MAX_PATH, Reference, label_control};
use std::sync::Arc;

/// Maximum bytes per literal author or message search.
pub const MAX_TERM: usize = 512;
/// Limit the work needed to restore an older page with no cached frontier.
pub const MAX_RESULTS: u32 = 32_768;
/// Columns in the graph. Wider walks keep the commits and flag missing edges.
pub const MAX_LANES: usize = 32;

/// Predicates combined in one history query. Empty fields impose no restriction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Match an author name or email address.
    pub author: String,
    /// Match the message including its body.
    pub message: String,
    /// First UTC committer day, inclusive.
    pub since: String,
    /// Last UTC committer day, inclusive.
    pub until: String,
    /// Hexadecimal prefix of the commit ID.
    pub object: String,
    /// Literal path typed for a repository-relative history search.
    pub literal: String,
    /// Exact bytes from an earlier file selection, mutually exclusive with a typed path.
    pub path: Option<Vec<u8>>,
    /// Follow renames for one file.
    pub follow: bool,
}

impl Filter {
    /// Path bytes for the adapter to validate as a literal pathspec.
    #[must_use]
    pub fn path(&self) -> Option<&[u8]> {
        self.path
            .as_deref()
            .or_else(|| (!self.literal.is_empty()).then_some(self.literal.as_bytes()))
    }

    /// Check search form and bounds independently of repository contents.
    #[must_use]
    pub fn valid(&self) -> bool {
        [&self.author, &self.message]
            .iter()
            .all(|s| s.len() <= MAX_TERM && !s.chars().any(label_control))
            && [&self.since, &self.until]
                .iter()
                .all(|s| s.is_empty() || valid_day(s))
            && (self.until.is_empty() || self.since <= self.until)
            && self.object.len() <= 64
            && self.object.as_bytes().iter().all(u8::is_ascii_hexdigit)
            && (self.literal.is_empty()
                || (self.path.is_none() && !self.literal.chars().any(label_control)))
            && self.path().map_or(!self.follow, |p| {
                !p.is_empty() && p.len() <= MAX_PATH && !p.contains(&0)
            })
    }
}

/// Strict Gregorian calendar day, preventing Git's relative date parsing.
#[must_use]
pub fn valid_day(value: &str) -> bool {
    if value.len() != 10 || !value.is_ascii() || &value[4..5] != "-" || &value[7..8] != "-" {
        return false;
    }
    let number = |part: &str| {
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse::<u32>().ok())
            .flatten()
    };
    let (Some(year), Some(month), Some(day)) = (
        number(&value[..4]),
        number(&value[5..7]),
        number(&value[8..]),
    ) else {
        return false;
    };
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    year >= 1970 && (1..=days).contains(&day)
}

/// A capture of the repository names and their immutable commit IDs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tips {
    /// Resolved HEAD, including a detached commit.
    pub head: Option<String>,
    /// Local branch at the time of capture, if attached.
    pub branch: Option<String>,
    /// Named commits in the sidebar, including tags and stashes.
    pub references: Vec<Reference>,
    /// Linked registrations can change independently of named refs.
    pub worktrees: Vec<super::Worktree>,
    /// Some older commits may lie outside this repository.
    pub shallow: bool,
    /// The ref list was cut short.
    pub incomplete: bool,
}

/// Server-owned state retained between requests for the same snapshot.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Walk {
    /// Shared by every page until the user refreshes.
    pub tips: Arc<Tips>,
    /// Geometry of the latest page.
    pub graph: Arc<Graph>,
    next: Option<Arc<Cursor>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cursor {
    at: Option<String>,
    offset: u32,
    frontier: Frontier,
}

/// One bounded page against frozen tips or a previously selected commit.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    /// Server-owned navigation state.
    pub walk: Walk,
    /// Index of the first result.
    pub offset: u32,
    /// Single tip, or all captured refs when absent.
    pub at: Option<String>,
    /// Search restrictions.
    pub filter: Box<Filter>,
}

/// Result of one history request. Each commit keeps its actual parent IDs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// Frozen tips, graph and continuation.
    pub walk: Walk,
    /// Index of the first result.
    pub offset: u32,
    /// Selected tip.
    pub at: Option<String>,
    /// Active search.
    pub filter: Box<Filter>,
    /// Matching commits in topological order.
    pub commits: Vec<Commit>,
    /// Another page is available.
    pub more_commits: bool,
    /// Current tips differ from those captured for this walk.
    pub moved: bool,
    /// One or more results or fields could not be returned in full.
    pub incomplete: bool,
}

/// Graph geometry computed before the page goes to a window.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Graph {
    /// One entry per commit until the layout budget is exhausted.
    pub lanes: Vec<Lane>,
    /// Number of columns used anywhere on the page.
    pub width: u8,
    /// The layout could not represent all edges.
    pub overflow: bool,
}

/// One row in the graph, with colours that survive column changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lane {
    /// Column of the commit dot.
    pub column: u8,
    /// Colour of the commit dot.
    pub color: u8,
    /// Colours of the upper half of the row, indexed by column.
    pub incoming: Vec<u8>,
    /// Lower half edges as (source column, target column, colour).
    pub outgoing: Vec<(u8, u8, u8)>,
}

/// Unfinished parent edges in display order, bounded by [`MAX_LANES`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Frontier {
    active: Vec<(Arc<str>, u8)>,
    next: u8,
    overflow: bool,
}

impl Walk {
    /// Start a walk against these frozen tips.
    #[must_use]
    pub fn new(tips: Tips) -> Self {
        Self {
            tips: Arc::new(tips),
            ..Self::default()
        }
    }

    /// Carry the previous page forward only for this same walk and exact offset.
    pub fn resume(&self, at: Option<&str>, offset: u32) -> Option<Frontier> {
        if offset == 0 {
            return Some(Frontier::default());
        }
        let cursor = self.next.as_ref()?;
        (cursor.at.as_deref() == at && cursor.offset == offset).then(|| cursor.frontier.clone())
    }

    /// Compute this page's geometry and replace the single cached continuation.
    pub fn layout(
        &mut self,
        at: Option<&str>,
        offset: u32,
        mut frontier: Frontier,
        commits: &[Commit],
    ) {
        let mut graph = Graph::default();
        for commit in commits {
            let Some(row) = frontier.advance(&commit.oid, &commit.parents) else {
                break;
            };
            let columns = frontier.active.len().max(row.incoming.len());
            graph.width = graph
                .width
                .max(u8::try_from(columns).unwrap_or_default())
                .max(row.column + 1);
            graph.lanes.push(row);
        }
        graph.overflow = frontier.overflow;
        self.graph = Arc::new(graph);
        self.next = Some(Arc::new(Cursor {
            at: at.map(str::to_owned),
            offset: offset.saturating_add(u32::try_from(commits.len()).unwrap_or_default()),
            frontier,
        }));
    }
}

impl Frontier {
    fn color(&mut self) -> u8 {
        let color = self.next;
        self.next = self.next.wrapping_add(1);
        color
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.active.iter().position(|(x, _)| x.as_ref() == id)
    }

    /// Advance one topologically ordered row. Replay uses the same logic as the displayed page.
    pub fn advance(&mut self, id: &str, parents: &[String]) -> Option<Lane> {
        if self.overflow {
            return None;
        }
        let before = self.active.clone();
        let column = self.position(id).unwrap_or(before.len());
        if column >= MAX_LANES {
            self.overflow = true;
            return None;
        }
        let color = if column == before.len() {
            self.color()
        } else {
            self.active.remove(column).1
        };
        for (i, parent) in parents.iter().enumerate() {
            if self.position(parent).is_none() {
                if self.active.len() == MAX_LANES {
                    self.overflow = true;
                    return None;
                }
                let ink = if i == 0 { color } else { self.color() };
                self.active.insert(
                    (column + i).min(self.active.len()),
                    (Arc::from(parent.as_str()), ink),
                );
            }
        }
        let mut outgoing = Vec::new();
        let column = u8::try_from(column).ok()?;
        for (from, (old, ink)) in (0_u8..).zip(&before) {
            if from != column
                && let Some(to) = self.position(old)
            {
                outgoing.push((from, u8::try_from(to).ok()?, *ink));
            }
        }
        for (to, (target, ink)) in (0_u8..).zip(&self.active) {
            if parents.iter().any(|parent| parent == target.as_ref()) {
                outgoing.push((column, to, *ink));
            }
        }
        let incoming = before.into_iter().map(|(_, c)| c).collect();
        Some(Lane {
            column,
            color,
            incoming,
            outgoing,
        })
    }
}

#[cfg(test)]
mod tests;
