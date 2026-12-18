//! Cache only indices into this pane's rows. Folding never changes the row sent to Git.
use super::Change;
use std::collections::{BTreeMap, BTreeSet};
use witty_protocol::GitSnapshot;

#[derive(Default)]
pub(in crate::app::git) struct Tree {
    generation: Option<u64>,
    folded: BTreeSet<String>,
    pub(super) entries: Vec<Entry>,
}

pub(super) struct Entry {
    pub index: usize,
    pub depth: u8,
    // A folder points to the end of its prefix in one of its children's paths.
    pub folder: Option<usize>,
}

#[derive(Default)]
struct Directory<'a> {
    children: BTreeMap<&'a str, Directory<'a>>,
    files: Vec<usize>,
    first: usize,
}

impl Directory<'_> {
    fn flatten(&self, tree: &mut Tree, depth: u8) {
        for (prefix, child) in &self.children {
            tree.entries.push(Entry {
                index: child.first,
                depth,
                folder: Some(prefix.len()),
            });
            if !tree.folded.contains(*prefix) {
                child.flatten(tree, depth + 1);
            }
        }
        tree.entries.extend(self.files.iter().map(|&index| Entry {
            index,
            depth,
            folder: None,
        }));
    }
}

impl Tree {
    pub(super) fn load(&mut self, data: &GitSnapshot, rows: &[Change], generation: u64) {
        if self.generation == Some(generation) {
            return;
        }
        let mut root = Directory::default();
        let mut present = BTreeSet::new();
        for (index, change) in rows.iter().enumerate() {
            let path = data.files[change.row as usize].path.as_str();
            let mut dir = &mut root;
            // Bound nesting even for a very deep path. The last row shows the remaining suffix.
            for (end, _) in path.match_indices('/').take(6) {
                let prefix = &path[..end];
                present.insert(prefix);
                dir = dir.children.entry(prefix).or_default();
                dir.first = index;
            }
            dir.files.push(index);
        }
        self.folded.retain(|p| present.contains(p.as_str()));
        self.entries.clear();
        root.flatten(self, 0);
        self.generation = Some(generation);
    }
    pub(super) fn collapsed(&self, path: &str) -> bool {
        self.folded.contains(path)
    }
    pub(super) fn toggle(&mut self, path: &str) {
        if !self.folded.remove(path) {
            self.folded.insert(path.to_owned());
        }
        self.generation = None;
    }
}
