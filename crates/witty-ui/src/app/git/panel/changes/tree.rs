//! Cache only indices into this pane's rows. Folding never changes the row sent to Git.
use super::row;
use crate::chrome::ChromeColors;
use egui::{Rect, Ui, vec2};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(in crate::app::git) struct Tree {
    generation: Option<u64>,
    folded: BTreeSet<String>,
    entries: Vec<Entry>,
}

struct Entry {
    index: usize,
    depth: u8,
    // A folder points to the end of its prefix in one of its children's paths.
    folder: Option<usize>,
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
    pub(in crate::app::git) fn load<'a>(
        &mut self,
        paths: impl Iterator<Item = &'a str>,
        generation: u64,
        filter: &str,
        flat: bool,
    ) -> bool {
        if self.generation == Some(generation) {
            return false;
        }
        let mut root = Directory::default();
        let mut present = BTreeSet::new();
        for (index, path) in paths.enumerate() {
            if !filter.is_empty() && !path.to_lowercase().contains(filter) {
                continue;
            }
            if flat || !filter.is_empty() {
                root.files.push(index);
                continue;
            }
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
        if !flat && filter.is_empty() {
            self.folded.retain(|p| present.contains(p.as_str()));
        }
        self.entries.clear();
        root.flatten(self, 0);
        self.generation = Some(generation);
        true
    }
    pub(super) fn visible_files(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries
            .iter()
            .filter(|entry| entry.folder.is_none())
            .map(|entry| entry.index)
    }
    pub(super) fn invalidate(&mut self) {
        self.generation = None;
    }
    fn toggle(&mut self, path: &str) {
        if !self.folded.remove(path) {
            self.folded.insert(path.to_owned());
        }
        self.generation = None;
    }
}

impl Tree {
    pub(in crate::app::git) fn show<'a>(
        &mut self,
        ui: &mut Ui,
        id: impl std::hash::Hash + std::fmt::Debug,
        c: &ChromeColors,
        path: impl Fn(usize) -> &'a str,
        mut file: impl FnMut(&mut Ui, usize, Rect, &str),
    ) {
        if self.entries.is_empty() {
            ui.weak("No matching files");
            return;
        }
        ui.spacing_mut().item_spacing.y = 0.;
        let mut toggle = None;
        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink(false)
            .show_rows(ui, row::FILE, self.entries.len(), |ui, range| {
                for entry in &self.entries[range] {
                    let path = path(entry.index);
                    let mut rect = ui.allocate_space(vec2(ui.available_width(), row::FILE)).1;
                    let offset =
                        (f32::from(entry.depth) * row::INDENT).min((rect.width() - 86.).max(0.));
                    rect.set_left(rect.left() + offset);
                    if let Some(end) = entry.folder {
                        let prefix = &path[..end];
                        let response =
                            ui.interact(rect, ui.scope_id().with(prefix), egui::Sense::click());
                        row::background(ui, &response, false, c);
                        row::chevron(
                            ui,
                            rect.left_center() + vec2(10., 0.),
                            !self.folded.contains(prefix),
                            c,
                        );
                        crate::app::git::icons::Icon::Folder.paint(
                            ui,
                            rect.left_center() + vec2(29., 0.),
                            c.dim,
                        );
                        let name = prefix.rsplit('/').next().unwrap_or(prefix);
                        crate::line_text::paint(
                            ui.painter(),
                            name,
                            rect.left() + 44.,
                            rect.right() - 5.,
                            rect.center().y,
                            (&egui::FontId::proportional(13.), c.strong),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), name)
                        });
                        if response.on_hover_text(prefix).clicked() {
                            toggle = Some(prefix);
                        }
                    } else {
                        let name = path
                            .splitn(usize::from(entry.depth) + 1, '/')
                            .last()
                            .unwrap_or(path);
                        file(ui, entry.index, rect, name);
                    }
                }
            });
        if let Some(path) = toggle {
            self.toggle(path);
        }
    }
}
