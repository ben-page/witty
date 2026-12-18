//! A virtualized history page. The `controls` handle paging and server searches,
//! `refs` manages pins and branch selection, and `paint` draws the server's geometry.
//! Headless interactions live in `tests`.

use super::review::Intent;
use crate::chrome::ChromeColors;
use egui::{ScrollArea, Sense, Ui, vec2};
use witty_protocol::{
    GitCommit, GitSnapshot,
    review::{Comparison, history},
};

mod controls;
mod paint;
mod refs;
#[cfg(test)]
mod tests;

const HEIGHT: f32 = 26.0;

#[derive(Clone, Default)]
pub(super) struct History {
    pub search: String,
    draft: controls::Draft,
    refs: refs::Picker,
    applied: Option<String>,
    description: Option<String>,
    visible: Vec<usize>,
}

impl History {
    pub(super) fn clear_filter(&mut self) {
        self.search.clear();
        self.draft = controls::Draft::default();
        self.received();
    }

    /// Invalidate index caches when the active board or page changes.
    pub(super) fn received(&mut self) {
        self.applied = None;
        self.description = None;
        self.refs.invalidate();
    }

    fn filter(&mut self, commits: &[GitCommit]) {
        if self.applied.as_deref() == Some(&self.search) {
            return;
        }
        self.applied = Some(self.search.clone());
        self.visible.clear();
        let needle = self.search.trim().to_lowercase();
        for (index, commit) in commits.iter().enumerate() {
            if needle.is_empty()
                || [
                    &*commit.subject,
                    &*commit.author,
                    &*commit.oid,
                    &*commit.refs,
                ]
                .iter()
                .any(|s| s.to_lowercase().contains(&needle))
            {
                self.visible.push(index);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Input<'a> {
    pub data: &'a GitSnapshot,
    pub page: Option<&'a history::Page>,
    pub selected: Option<&'a str>,
    pub marked: Option<&'a str>,
    pub reveal: bool,
}

impl<'a> Input<'a> {
    fn commits(self) -> &'a [GitCommit] {
        self.page.map_or(&self.data.commits, |p| &p.commits)
    }

    fn request(self) -> history::Request {
        self.page.map_or_default(|p| p.request.clone())
    }

    fn graph(self) -> &'a history::Graph {
        self.page.map_or(&self.data.graph, |p| &p.graph)
    }
}

pub(super) fn draw(
    ui: &mut Ui,
    h: &mut History,
    input: Input<'_>,
    c: &ChromeColors,
) -> Option<Intent> {
    let action = controls::draw(ui, h, input, c);
    let commits = input.commits();
    h.filter(commits);
    if h.visible.is_empty() {
        let message = if !commits.is_empty() {
            "No matching commits in this page"
        } else if input.page.is_some() {
            "No commits match this search"
        } else {
            "No commits yet"
        };
        ui.label(message);
        return action;
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let mut scroll = ScrollArea::both()
        .id_salt("commits")
        .auto_shrink([false, false]);
    if input.reveal
        && let Some(i) = h.visible.iter().position(|&index| {
            commits
                .get(index)
                .is_some_and(|x| Some(x.oid.as_str()) == input.selected)
        })
    {
        let center = (f32::from(u16::try_from(i).unwrap_or_default()) + 0.5) * HEIGHT;
        scroll = scroll.vertical_scroll_offset((center - ui.available_height() * 0.5).max(0.0));
    }
    let show_edges = h.search.trim().is_empty();
    let width = if show_edges {
        paint::width(input.graph(), ui.available_width())
    } else {
        0.0
    };
    let mut selected = None;
    scroll.show_rows(ui, HEIGHT, h.visible.len(), |ui, range| {
        ui.set_min_width(width + 170.0);
        for &index in &h.visible[range] {
            let Some(commit) = commits.get(index) else {
                continue;
            };
            let (_, rect) = ui.allocate_space(vec2(ui.available_width(), HEIGHT));
            let id = ui.scope_id().with(("commit", commit.oid.as_str()));
            let response = ui.interact(rect, id, Sense::click());
            if !ui.is_rect_visible(rect) {
                continue;
            }
            paint::row(ui, &response, commit, input, index, width, c);
            selected = activate(ui, &response, commit, input).or(selected.take());
        }
    });
    selected.or(action)
}

fn activate(ui: &Ui, r: &egui::Response, commit: &GitCommit, input: Input<'_>) -> Option<Intent> {
    let id = &commit.oid;
    let tree = || Intent::Tree {
        at: id.clone(),
        folder: None,
    };
    let compare = |merge_base| Intent::Compare {
        to: id.clone(),
        merge_base,
    };
    let can_compare = input.marked.is_some_and(|mark| mark != id.as_str());
    if r.double_clicked() {
        return Some(tree());
    }
    if r.clicked() {
        return Some(if ui.input(|i| i.modifiers.command) {
            Intent::Mark(id.clone())
        } else if can_compare && ui.input(|i| i.modifiers.shift) {
            compare(false)
        } else {
            Intent::Inspect(id.clone())
        });
    }
    let mut action = None;
    r.context_menu(|ui| {
        if ui.button("Inspect commit").clicked() {
            action = Some(Intent::Inspect(id.clone()));
        }
        if ui.button("Browse tree").clicked() {
            action = Some(tree());
        }
        if ui.button("Changed files").clicked() {
            action = Some(Intent::Files(Comparison::commit(id.clone())));
        }
        if ui.button("History from here").clicked() {
            action = Some(Intent::History(history::Request::branch(id.clone())));
        }
        ui.separator();
        if commit.parents.len() > 1
            && let Some(range) = parent_comparison(ui, commit)
        {
            action = Some(Intent::Range(range));
        }
        if ui.button("Mark for comparison").clicked() {
            action = Some(Intent::Mark(id.clone()));
        }
        if can_compare {
            if ui.button("Compare with marked").clicked() {
                action = Some(compare(false));
            }
            if ui.button("Compare from merge base").clicked() {
                action = Some(compare(true));
            }
        }
        if ui.button("Copy commit ID").clicked() {
            ui.ctx().copy_text(id.to_string());
            ui.close();
        }
        if action.is_some() {
            ui.close();
        }
    });
    action
}

fn parent_comparison(ui: &mut Ui, commit: &GitCommit) -> Option<Comparison> {
    let mut selected = None;
    ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
        for (i, parent) in commit.parents.iter().enumerate() {
            if ui
                .button(format!("Compare with parent {}", i + 1))
                .on_hover_text(parent.as_str())
                .clicked()
            {
                selected = Some(Comparison {
                    from: Some(parent.clone()),
                    to: commit.oid.clone(),
                    merge_base: false,
                });
            }
        }
    });
    selected
}
