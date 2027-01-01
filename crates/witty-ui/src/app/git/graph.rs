//! A virtualized history page. The `controls` handle paging and server searches,
//! `refs` manages pins and branch selection, and `paint` draws the server's geometry.
//! Headless interactions live in `tests`.

use super::{Action, context, review::Intent, write};
use crate::chrome::ChromeColors;
use crate::hover::Hover as _;
use egui::{ScrollArea, Sense, Ui, vec2};
use witty_protocol::{
    GitCommit, GitSnapshot,
    review::{Comparison, Oid, history},
};

mod controls;
mod paint;
pub(super) use paint::lane_colors;
mod refs;
pub(super) use refs::Picker;
#[cfg(test)]
mod tests;

const HEIGHT: f32 = 26.0;

pub(super) fn chip_background(
    ui: &Ui,
    rect: egui::Rect,
    fill: egui::Color32,
    ink: egui::Color32,
    icon: Option<super::icons::Icon>,
) {
    let border = if matches!(icon, Some(super::icons::Icon::Tag)) {
        egui::Stroke::new(1., ink)
    } else {
        egui::Stroke::NONE
    };
    ui.painter()
        .rect(rect, 4., fill, border, egui::StrokeKind::Inside);
}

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
    pub default_branch: Option<super::hosting::DefaultBranch<'a>>,
    pub page: Option<&'a history::Page>,
    pub selected: Option<&'a str>,
    pub marked: Option<&'a str>,
    pub pair: Option<(&'a Oid, &'a Oid)>,
    pub reveal: bool,
    pub inspector: super::review::Inspector,
}

impl<'a> Input<'a> {
    fn commits(self) -> &'a [GitCommit] {
        self.page.map_or(&self.data.commits, |p| &p.commits)
    }

    pub(super) fn request(self) -> history::Request {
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
    cx: &write::Context<'_>,
    state: &mut write::State,
) -> Option<Action> {
    let c = cx.c;
    let action = controls::draw(ui, h, input, c).map(Action::Review);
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
            if response.clicked() {
                response.request_focus();
            }
            if response.has_focus()
                && !state.active()
                && !egui::Popup::is_any_open(ui.ctx())
                && let Some(full) = context::copy_key(ui)
            {
                if let Some((from, to)) = input.pair {
                    context::copy_commits(ui, commits, &[from, to], full);
                } else {
                    context::copy_commits(ui, commits, &[&commit.oid], full);
                }
            }
            selected = activate(ui, &response, commit, input)
                .map(Action::Review)
                .or(selected.take());
            context::popup(&response, c, |ui| {
                let action = if let Some((from, to)) = input.pair
                    && (&commit.oid == from || &commit.oid == to)
                {
                    context::pair(ui, state, cx, from, to, input.commits())
                } else {
                    context::commit(ui, state, cx, commit, input, &mut h.refs)
                };
                selected = action.or(selected.take());
            });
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
    let mods = ui.input(|i| i.modifiers);
    if r.double_clicked() && !(mods.shift || mods.command || mods.ctrl) {
        return Some(tree());
    }
    if !r.clicked() {
        return None;
    }
    if mods.shift && input.marked.is_some_and(|mark| mark != id.as_str()) {
        return Some(Intent::Compare {
            to: id.clone(),
            merge_base: false,
        });
    }
    if mods.command || mods.ctrl || mods.shift {
        // History is newest first. Choose the same direction regardless of click order.
        let mut endpoints = input
            .commits()
            .iter()
            .filter(|m| Some(m.oid.as_str()) == input.selected || m.oid == *id);
        if let (Some(newer), Some(older)) = (endpoints.next(), endpoints.next()) {
            return Some(Intent::Files(Comparison {
                from: Some(older.oid.clone()),
                to: newer.oid.clone(),
                merge_base: false,
            }));
        }
        if mods.command || mods.ctrl {
            return Some(Intent::Mark(id.clone()));
        }
    }
    Some(input.inspector.open(id.clone()))
}

pub(super) fn parent_comparison(ui: &mut Ui, commit: &GitCommit) -> Option<Comparison> {
    let mut selected = None;
    ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
        for (i, parent) in commit.parents.iter().enumerate() {
            if ui
                .button(format!("Compare with parent {}", i + 1))
                .hover_text(parent.as_str())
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
