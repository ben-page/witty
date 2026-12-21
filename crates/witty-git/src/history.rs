//! Read topologically ordered commits against frozen object IDs. The `log` module
//! applies predicates and restores a frontier when revisiting an older page.

use crate::{
    parse::{self, label, oid},
    read::literal,
    runner::Run,
};
use std::collections::HashSet;
use std::fmt::Write as _;
use witty_core::git::{
    Commit, Failure, MAX_COMMITS, MAX_REFS, RefKind, Reference, Snapshot,
    history::{Filter, MAX_RESULTS, Page, Request, Tips, Walk},
};

mod log;

impl Run<'_> {
    pub(crate) fn initial_history(&self, s: &mut Snapshot) -> Result<(), Failure> {
        let mut tips = self.head_state()?;
        if s.bare {
            s.head.clone_from(&tips.head);
        } else if s.head != tips.head {
            // Status and the ref list can race a checkout. Keep the status identity.
            s.incomplete = true;
            tips.head.clone_from(&s.head);
        }
        tips.worktrees.clone_from(&s.worktrees);
        tips.references = commits_only(&s.references).cloned().collect();
        tips.incomplete = s.references.len() == MAX_REFS;
        let page = self.read_history(&Request {
            walk: Walk::new(tips),
            ..Request::default()
        })?;
        s.walk = page.walk;
        s.commits = page.commits;
        s.more_commits = page.more_commits;
        s.incomplete |= page.incomplete;
        Ok(())
    }

    pub(crate) fn history(&self, query: &Request) -> Result<Page, Failure> {
        let mut page = self.read_history(query)?;
        page.moved = self.history_moved(&query.walk)?;
        Ok(page)
    }

    pub(crate) fn history_moved(&self, walk: &Walk) -> Result<bool, Failure> {
        let current = self.head_state()?;
        let original = &walk.tips;
        if original.head != current.head
            || original.branch != current.branch
            || original.shallow != current.shallow
        {
            return Ok(true);
        }
        let mut s = Snapshot::default();
        self.references(&mut s)?;
        parse::worktrees(
            &mut s,
            &self.run(
                &["worktree", "list", "--porcelain", "-z"],
                crate::read::RECORD_BYTES,
            )?,
        );
        Ok(s.worktrees != original.worktrees
            || !commits_only(&s.references).eq(&original.references))
    }

    /// HEAD can be unborn or detached. Exit 1 is expected for those two queries.
    pub(crate) fn head_state(&self) -> Result<Tips, Failure> {
        let out = self.paths(
            &[
                "rev-parse",
                "--is-shallow-repository",
                "--verify",
                "--quiet",
                "HEAD",
            ],
            &[],
            128,
            true,
        )?;
        let branch = self.paths(&["symbolic-ref", "--quiet", "HEAD"], &[], 4096, true)?;
        if out.cut || branch.cut {
            return Err(Failure::Read);
        }
        let mut lines = out
            .bytes
            .strip_suffix(b"\n")
            .ok_or(Failure::Read)?
            .split(|b| *b == b'\n');
        let shallow = match lines.next() {
            Some(b"true") => true,
            Some(b"false") => false,
            _ => return Err(Failure::Read),
        };
        let head = match lines.next() {
            Some(id) if oid(id) => Some(label(id)),
            None => None,
            _ => return Err(Failure::Read),
        };
        let branch = branch.bytes.strip_suffix(b"\n").map(label);
        Ok(Tips {
            head,
            branch,
            worktrees: Vec::new(),
            shallow,
            ..Tips::default()
        })
    }

    fn read_history(&self, q: &Request) -> Result<Page, Failure> {
        if q.offset >= MAX_RESULTS || !q.filter.valid() {
            return Err(Failure::Invalid);
        }
        let path = q.filter.path().map(literal).transpose()?;
        let tips = revisions(q)?;
        let mut result = Page {
            walk: q.walk.clone(),
            at: q.at.clone(),
            offset: q.offset,
            filter: q.filter.clone(),
            incomplete: q.walk.tips.incomplete,
            ..Page::default()
        };
        result.walk.graph = std::sync::Arc::default();
        if tips.is_empty() {
            return Ok(result);
        }
        let (out, partial) = self.log_page(q, &tips, path)?;
        let mut rows = Snapshot::default();
        parse::commits(&mut rows, &out)?;
        let remaining = (MAX_RESULTS - q.offset) as usize;
        result.incomplete |= partial
            || rows.incomplete
            || out.cut
            || rows.commits.len() > remaining
            || (rows.more_commits && remaining <= MAX_COMMITS);
        rows.commits.truncate(remaining);
        result.more_commits =
            rows.more_commits && remaining > MAX_COMMITS && rows.commits.len() == MAX_COMMITS;
        result.commits = rows.commits;
        for row in &mut result.commits {
            result.incomplete |= decorate(row, &q.walk.tips);
        }
        // A filtered walk can omit intermediate parents. Do not draw invented edges.
        if *q.filter == Filter::default() {
            let frontier = match q.walk.resume(q.at.as_deref(), q.offset) {
                Some(frontier) => frontier,
                None => self.replay(&tips, q.offset)?,
            };
            result
                .walk
                .layout(q.at.as_deref(), q.offset, frontier, &result.commits);
        }
        Ok(result)
    }
}

fn commits_only(refs: &[Reference]) -> impl Iterator<Item = &Reference> {
    refs.iter().filter(|r| r.oid.is_some())
}

fn revisions(q: &Request) -> Result<Vec<&str>, Failure> {
    let tips = &q.walk.tips;
    let ids = if let Some(at) = q.at.as_deref() {
        vec![at]
    } else {
        let mut seen = HashSet::new();
        tips.references
            .iter()
            .filter_map(|r| r.oid.as_deref())
            .chain(tips.head.as_deref())
            .filter(|id| seen.insert(*id))
            .collect::<Vec<_>>()
    };
    if ids.len() > MAX_REFS + 1 || ids.iter().any(|id| !oid(id.as_bytes())) {
        return Err(Failure::Invalid);
    }
    Ok(ids)
}

/// Decorations are part of the same snapshot as the walk, even after a ref moves.
fn decorate(row: &mut Commit, tips: &Tips) -> bool {
    let mut incomplete = row.author.len() > 512 || row.date.len() > 64 || row.subject.len() > 1024;
    if tips.head.as_ref() == Some(&row.oid) {
        row.refs.push_str("HEAD");
    }
    for r in &tips.references {
        if r.oid.as_ref() != Some(&row.oid) {
            continue;
        }
        if !row.refs.is_empty() {
            row.refs.push_str(", ");
        }
        if r.kind == RefKind::Tag {
            let _ = write!(row.refs, "tag: {}", r.name);
        } else {
            row.refs.push_str(&r.name);
        }
        if witty_core::truncate_bytes(&mut row.refs, 2048) {
            incomplete = true;
            break;
        }
    }
    incomplete
}
