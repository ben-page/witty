//! Convert domain pages on the reader worker and authorize linked revisions and paths.

use super::{
    Anchor, Change, Content, Entry, Files, Format, Line, MAX_FILES, Origin, PAGE_LINES, Page,
    Previous, Tree, domain,
};
use crate::review::{Comparison, Oid, Publication};
use crate::{WireText, WireVec};

impl Page {
    /// Publish exactly the commits and paths selectable from the returned page.
    #[must_use]
    pub fn publish(page: &domain::Page, p: &mut Publication) -> Self {
        match page {
            domain::Page::Tree(t) => Self::Tree(Tree {
                at: p.oid(&t.at),
                folder: t.folder.as_deref().map(|path| p.path(path)),
                parent: t.folder.as_deref().and_then(|path| {
                    let slash = path.iter().rposition(|&b| b == b'/')?;
                    Some(p.path(&path[..slash]))
                }),
                entries: WireVec::cut(
                    t.entries
                        .iter()
                        .take(MAX_FILES)
                        .map(|e| Entry {
                            path: p.path(&e.path),
                            mode: e.mode,
                            oid: Oid::cut(&e.oid),
                            size: e.size,
                        })
                        .collect(),
                ),
                page: t.page,
                sort: t.sort,
                more: t.more,
                incomplete: t.incomplete || t.entries.len() > MAX_FILES,
            }),
            domain::Page::Files(f) => Self::Files(Files {
                range: Comparison {
                    from: f.range.from.as_deref().map(|id| p.oid(id)),
                    to: p.oid(&f.range.to),
                    merge_base: f.range.merge_base,
                },
                base: f.base.as_deref().map(|id| p.oid(id)),
                changes: WireVec::cut(
                    f.changes
                        .iter()
                        .take(MAX_FILES)
                        .map(|change| Change {
                            status: change.status,
                            before: change.before,
                            after: change.after,
                            path: p.path(&change.path),
                            original: change.original.as_deref().map(|path| p.path(path)),
                        })
                        .collect(),
                ),
                page: f.page,
                more: f.more,
                incomplete: f.incomplete || f.changes.len() > MAX_FILES,
            }),
            domain::Page::Content(c) => Self::Content(Content::publish(c, p)),
        }
    }
}

impl Content {
    fn publish(c: &domain::Content, p: &mut Publication) -> Self {
        let lines = c
            .lines
            .iter()
            .take(PAGE_LINES)
            .map(|line| Line {
                text: WireText::cut(&line.text),
                origin: line.origin.as_ref().map(|o| {
                    Box::new(Origin {
                        at: p.oid(&o.at),
                        path: p.path(&o.path),
                        line: o.line,
                        author: WireText::cut(&o.author),
                        summary: WireText::cut(&o.summary),
                        previous: o.previous.as_ref().map(|prev| Previous {
                            at: p.oid(&prev.at),
                            path: p.path(&prev.path),
                        }),
                    })
                }),
            })
            .collect();
        Self {
            at: p.oid(&c.request.at),
            path: p.path(&c.request.path),
            blame: c.request.blame,
            line: c.request.line,
            expanded: c.request.expanded,
            mode: c.mode,
            size: c.size,
            format: match c.format {
                domain::Format::Text => Format::Text,
                domain::Format::Binary => Format::Binary,
                domain::Format::Image => Format::Image,
            },
            first: c.first,
            total: c.total,
            lines: WireVec::cut(lines),
            incomplete: c.incomplete || c.lines.len() > PAGE_LINES,
            anchor: match c.anchor {
                domain::Anchor::Requested => Anchor::Requested,
                domain::Anchor::Matched => Anchor::Matched,
                domain::Anchor::Nearest => Anchor::Nearest,
                domain::Anchor::Limited => Anchor::Limited,
            },
        }
    }
}
