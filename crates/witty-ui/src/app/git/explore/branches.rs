//! Inline directory reads keep the root listing and file preview intact. Each child
//! belongs to the handle in its parent's reply, never to a display path.
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use super::{
    ChromeColors, DIRECTORY, Intent, Item, Oid, PathKey, Request, Tree, Ui, list, listing, pager,
    row, short,
};
use witty_protocol::{GitQuery, review::explore::Entry};

// Bound retained directory pages within the server's 24-reply selection window.
const MAX_BRANCHES: usize = 20;

#[derive(Default)]
pub(in crate::app::git) struct Branches {
    pages: HashMap<PathKey, Arc<Tree>>,
    queue: VecDeque<(PathKey, u16)>,
    rows: Vec<Row>,
    clicked: Option<PathKey>,
}

#[derive(Clone, Copy)]
struct Row {
    parent: Option<PathKey>,
    index: Option<usize>,
    indent: f32,
}

impl Branches {
    /// Share directory data with navigation history. Row indices, pending clicks and
    /// outstanding reads belong to the visible tree only.
    pub fn snapshot(&self) -> Self {
        Self {
            pages: self.pages.clone(),
            ..Self::default()
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn requested(&self, query: &GitQuery) -> Option<PathKey> {
        let GitQuery::Explore(q) = query else {
            return None;
        };
        let Request::Tree {
            folder: Some(key), ..
        } = q.as_ref()
        else {
            return None;
        };
        self.waiting(*key).then_some(*key)
    }

    pub fn contains(&self, root: &Tree, key: PathKey) -> bool {
        std::iter::once(root)
            .chain(self.pages.values().map(Arc::as_ref))
            .any(|t| t.entries.iter().any(|e| e.path.key == key))
    }

    pub fn waiting(&self, key: PathKey) -> bool {
        self.queue.iter().any(|&(k, _)| k == key)
    }

    fn open(&self, key: PathKey) -> bool {
        self.pages.contains_key(&key) || self.waiting(key)
    }

    fn remove(&mut self, key: PathKey) {
        self.queue.retain(|&(k, _)| k != key);
        if let Some(page) = self.pages.remove(&key) {
            for entry in &page.entries {
                if entry.mode == DIRECTORY {
                    self.remove(entry.path.key);
                }
            }
        }
    }

    pub fn toggle(&mut self, key: PathKey, page: Option<u16>) -> bool {
        self.rows.clear();
        if self.open(key) {
            self.remove(key);
            if page.is_none() {
                return true;
            }
        }
        if self.pages.len() + self.queue.len() >= MAX_BRANCHES {
            return false;
        }
        self.queue.push_back((key, page.unwrap_or(0)));
        true
    }

    pub fn next(&self, at: &Oid) -> Option<GitQuery> {
        let &(folder, page) = self.queue.front()?;
        Some(GitQuery::Explore(Box::new(Request::Tree {
            at: at.clone(),
            folder: Some(folder),
            page,
        })))
    }

    pub fn insert(&mut self, key: PathKey, tree: Tree) {
        self.queue.retain(|&(k, _)| k != key);
        self.pages.insert(key, Arc::new(tree));
        self.rows.clear();
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        root: &Tree,
        c: &ChromeColors,
        bare: bool,
        selected: Option<PathKey>,
    ) -> Option<Intent> {
        if self.rows.is_empty() {
            flatten(&mut self.rows, &self.pages, root, None, 0.);
        }
        let mut action = None;
        // The menu and pointer press belong to a path even if an earlier row expands.
        let id = ui.scope_id().with("file-tree");
        list(
            ui,
            (
                "tree",
                &root.at,
                &root.folder.as_ref().map(|p| p.key),
                root.page,
            ),
            self.rows.len(),
            |ui, i| {
                let row = self.rows[i];
                let tree = row.parent.map_or(root, |p| &self.pages[&p]);
                if let Some(index) = row.index {
                    let entry = &tree.entries[index];
                    let key = entry.path.key;
                    let folder = (entry.mode == DIRECTORY).then(|| self.open(key));
                    let name = entry.path.label.rsplit('/').next().unwrap_or_default();
                    let response = listing(
                        ui,
                        folder,
                        row.indent,
                        name,
                        id.with(key),
                        selected == Some(key),
                        c,
                    );
                    let item = Item {
                        at: &root.at,
                        path: &entry.path,
                        mode: entry.mode,
                    };
                    if response.clicked() {
                        let twice = response.double_clicked() && self.clicked == Some(key);
                        self.clicked = Some(key);
                        action = Some(if folder.is_some() && !twice {
                            Intent::ToggleFolder(key)
                        } else {
                            item.open()
                        });
                    }
                    action = entry_menu(&response, entry, &item, c, bare).or(action.take());
                } else if let Some(key) = row.parent {
                    ui.add_space(row.indent);
                    if let Some(page) = pager(ui, tree.page, tree.more) {
                        action = Some(Intent::FolderPage(key, page));
                    }
                    if tree.incomplete {
                        ui.colored_label(c.warn_text, "Partial directory listing");
                    } else if tree.entries.is_empty() {
                        ui.weak("Empty directory");
                    }
                }
            },
        );
        action
    }
}

// Rebuild only when a branch changes. The scroll area paints just its visible rows.
fn flatten(
    rows: &mut Vec<Row>,
    pages: &HashMap<PathKey, Arc<Tree>>,
    tree: &Tree,
    parent: Option<PathKey>,
    indent: f32,
) {
    if parent.is_some()
        && (tree.more || tree.page > 0 || tree.incomplete || tree.entries.is_empty())
    {
        rows.push(Row {
            parent,
            index: None,
            indent,
        });
    }
    for (index, e) in tree.entries.iter().enumerate() {
        rows.push(Row {
            parent,
            index: Some(index),
            indent,
        });
        if let Some(child) = pages.get(&e.path.key) {
            flatten(rows, pages, child, Some(e.path.key), indent + row::INDENT);
        }
    }
}

fn entry_menu(
    r: &egui::Response,
    entry: &Entry,
    item: &Item<'_>,
    c: &ChromeColors,
    bare: bool,
) -> Option<Intent> {
    let mut action = None;
    r.clone().on_hover_ui(|ui| {
        ui.label(entry.path.label.as_str());
        if entry.mode == DIRECTORY {
            ui.label("Click to expand or collapse. Double-click to open.");
        }
        ui.label(
            entry
                .size
                .map_or_else(|| short(&entry.oid).to_owned(), |n| format!("{n} bytes")),
        );
        ui.monospace(format!("{:06o}  {}", entry.mode, entry.oid));
    });
    super::super::context::popup(r, c, |ui| {
        action = item.menu(ui, bare);
        if ui.button("Copy object ID").clicked() {
            ui.ctx().copy_text(entry.oid.to_string());
            ui.close();
        }
    });
    action
}
