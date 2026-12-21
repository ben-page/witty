//! Reopen listings first. Only fresh replies can identify their children.

use super::{Detail, Page, Request, Review, explore};
use std::collections::HashMap;
use witty_core::git::explore::{DIRECTORY, GITLINK};
use witty_protocol::GitQuery;

#[derive(Default)]
pub(super) struct Paths {
    root: Option<(String, u16)>,
    expanded: HashMap<String, u16>,
    file: Option<File>,
    change: Option<String>,
}

struct File {
    name: String,
    blame: bool,
    line: u32,
    expanded: bool,
}

impl Review {
    pub(super) fn prepare_paths(&mut self) {
        let saved = &mut self.restore.paths;
        match &self.here.detail {
            Some(Detail::Compare {
                range,
                path: Some(path),
                ..
            }) => {
                saved.change = Some(path.label.to_string());
                let page = match self.listing.as_deref() {
                    Some(Page::Files(f)) => f.page,
                    _ => 0,
                };
                self.here.detail = Some(Detail::Explore(Box::new(Request::Files {
                    range: range.clone(),
                    page,
                })));
            }
            Some(Detail::Explore(q)) if !matches!(**q, Request::Files { .. }) => {
                let at = q.focus_oid().clone();
                let mut page = 0;
                if let Some(Page::Tree(tree)) = self.listing.as_deref().or(self.explorer.as_deref())
                {
                    saved.root = tree
                        .folder
                        .as_ref()
                        .map(|p| (p.label.to_string(), tree.page));
                    if saved.root.is_none() {
                        page = tree.page;
                    }
                    saved.expanded = self.paths.branches.expanded();
                    if let Request::Content {
                        path,
                        blame,
                        line,
                        expanded,
                        ..
                    } = **q
                        && let Some(name) = self.paths.branches.name(tree, path)
                    {
                        saved.file = Some(File {
                            name: name.to_owned(),
                            blame,
                            line,
                            expanded,
                        });
                    }
                } else if let Some(Page::Content(content)) = self.explorer.as_deref() {
                    // Blame can be opened directly from Working Copy without a tree.
                    let name = content.path.label.to_string();
                    saved.root = name
                        .rsplit_once('/')
                        .map(|(parent, _)| (parent.to_owned(), 0));
                    saved.file = Some(File {
                        name,
                        blame: content.blame,
                        line: content.line,
                        expanded: content.expanded,
                    });
                } else if let Request::Tree {
                    folder: None,
                    page: current,
                    ..
                } = **q
                {
                    page = current;
                }
                self.here.detail = Some(Detail::Explore(Box::new(Request::Tree {
                    at,
                    folder: None,
                    page,
                    sort: self.paths.branches.sort(),
                })));
            }
            _ => {}
        }
    }

    /// Return whether a restored selection needs its own read.
    pub fn explore(&mut self, id: u64, query: &GitQuery, page: Box<Page>) -> bool {
        let branches = &mut self.paths.branches;
        let child = branches.requested(query);
        if child.is_none() && !matches!(*page, Page::Content(_)) {
            branches.clear();
            self.list_id = id;
        }
        let next = match page.as_ref() {
            Page::Tree(tree) => self.restore.paths.tree(tree, branches),
            Page::Files(files) => self.restore.paths.change.take().and_then(|name| {
                let change = files
                    .changes
                    .iter()
                    .find(|ch| ch.path.label.as_str() == name)?;
                Some(Detail::Compare {
                    range: files.range.clone(),
                    path: Some(change.path.clone()),
                    original: change.original.clone(),
                })
            }),
            Page::Content(_) => None,
        };
        if let Some(key) = child
            && let Page::Tree(tree) = *page
        {
            branches.insert(key, tree);
        } else if matches!(*page, Page::Tree(_)) && self.listing.is_some() {
            // A sort change reloaded the root beside a file preview.
            self.listing = Some(page.into());
        } else {
            self.explorer = Some(page.into());
        }
        if let Some(detail) = next {
            self.here.detail = Some(detail);
            self.retain_listing();
            return true;
        }
        false
    }
}

impl Paths {
    fn tree(
        &mut self,
        tree: &explore::Tree,
        branches: &mut super::super::Branches,
    ) -> Option<Detail> {
        if let Some((target, page)) = &self.root {
            let folder = tree.entries.iter().find(|e| {
                let name = e.path.label.as_str();
                e.mode == DIRECTORY
                    && (target == name
                        || target
                            .strip_prefix(name)
                            .is_some_and(|tail| tail.starts_with('/')))
            })?;
            let reached = folder.path.label.as_str() == target;
            let page = if reached { *page } else { 0 };
            if reached {
                self.root = None;
            }
            return Some(Detail::Explore(Box::new(Request::Tree {
                at: tree.at.clone(),
                folder: Some(folder.path.key),
                page,
                sort: branches.sort(),
            })));
        }
        if !self.expanded.is_empty() {
            for entry in &tree.entries {
                if entry.mode == DIRECTORY
                    && let Some(page) = self.expanded.remove(entry.path.label.as_str())
                {
                    branches.toggle(entry.path.key, Some(page));
                }
            }
        }
        let file = self.file.as_ref()?;
        let entry = tree.entries.iter().find(|e| {
            !matches!(e.mode, DIRECTORY | GITLINK) && e.path.label.as_str() == file.name
        })?;
        let file = self.file.take()?;
        Some(Detail::Explore(Box::new(Request::Content {
            at: tree.at.clone(),
            path: entry.path.key,
            blame: file.blame,
            line: file.line,
            expanded: file.expanded,
        })))
    }
}
