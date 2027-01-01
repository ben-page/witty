//! Detail pane shared by the working copy and history. Buttons and context menus use the
//! same published paths, including the original name for a staged rename.

use super::super::{
    explore,
    review::{Detail, Intent},
};
use super::{Action, ChromeColors, View};
use crate::hover::Hover as _;
use egui::{Button, Label, RichText, Ui};
use witty_protocol::{
    GitCommit, GitFile, GitQuery, GitSnapshot,
    review::{Comparison, NamedPath, Oid, PathKey},
};

pub(super) fn short(at: &Oid) -> &str {
    at.get(..8).unwrap_or(at)
}

fn base(file: &GitFile, staged: bool) -> &'static str {
    if staged {
        "HEAD to Index"
    } else if file.conflict {
        "Conflict"
    } else if file.is_untracked_directory() {
        "Untracked directory"
    } else if file.xy == *b"??" {
        "New file"
    } else {
        "Index to Working tree"
    }
}

pub(super) fn working(
    ui: &mut Ui,
    data: &GitSnapshot,
    generation: u64,
    row: u32,
    line: Option<u32>,
) -> Option<Action> {
    let file = data.files.get(row as usize)?;
    if !data.bare
        && !file.is_untracked_directory()
        && file.xy[1] != b'D'
        && ui
            .button("Open in Editor")
            .hover_text("Open the current working file")
            .clicked()
    {
        return Some(Action::Review(Intent::Editor {
            path: PathKey::status(generation, row, false),
            line,
        }));
    }
    let at = data.head.as_ref()?;
    if matches!(file.xy[0], b'?' | b'A') {
        return None;
    }
    let path = || NamedPath {
        key: PathKey::status(generation, row, file.original.is_some()),
        label: file.original.as_ref().unwrap_or(&file.path).clone(),
    };
    if ui.button("File History").clicked() {
        return Some(Action::Review(Intent::Trace {
            at: at.clone(),
            path: path(),
            follow: true,
        }));
    }
    if ui
        .button("Blame")
        .hover_text("Blame the committed file at HEAD")
        .clicked()
    {
        return Some(Action::Review(Intent::Blame {
            at: at.clone(),
            path: path(),
        }));
    }
    None
}

pub(super) fn find_commit<'a>(
    view: &'a View,
    data: &'a GitSnapshot,
    oid: &Oid,
) -> Option<&'a GitCommit> {
    let page = view.review.page.as_ref();
    page.and_then(|p| p.commits.iter().find(|c| c.oid == *oid))
        .or_else(|| data.commits.iter().find(|c| c.oid == *oid))
}

fn title(view: &View, data: &GitSnapshot, range: &Comparison) -> String {
    if let Some(from) = &range.from {
        let name = if range.merge_base {
            "Merge base of "
        } else {
            ""
        };
        let arrow = if range.merge_base { " and " } else { " to " };
        let dest = if range.merge_base {
            format!(" to {}", short(&range.to))
        } else {
            String::new()
        };
        return format!("{name}{}{arrow}{}{dest}", short(from), short(&range.to));
    }
    let to = &range.to;
    if let Some(commit) = find_commit(view, data, to) {
        let merge = if commit.parents.len() > 1 {
            "  ·  first parent"
        } else {
            ""
        };
        return format!("{}{merge}", commit.subject);
    }
    if let Some(r) = data.references.iter().find(|r| r.oid.as_ref() == Some(to)) {
        return format!("{}  ·  {}  ·  Outside this history page", r.name, short(to));
    }
    format!("Commit {}", short(to))
}

pub(super) fn history_actions(
    ui: &mut Ui,
    view: &View,
    data: &GitSnapshot,
    range: &Comparison,
) -> Option<Action> {
    let to = &range.to;
    let mut action = None;
    if let Some(commit) = find_commit(view, data, to).filter(|c| c.parents.len() > 1) {
        ui.menu_button("Parents", |ui| {
            for (index, parent) in commit.parents.iter().enumerate() {
                if ui
                    .button(format!(
                        "Compare parent {}  ·  {}",
                        index + 1,
                        short(parent)
                    ))
                    .clicked()
                {
                    action = Some(Intent::Range(Comparison {
                        from: Some(parent.clone()),
                        to: to.clone(),
                        merge_base: false,
                    }));
                    ui.close();
                }
            }
        });
    }
    ui.menu_button("Compare", |ui| {
        let marked = view.review.marked.as_ref();
        let label = if marked == Some(to) {
            "Clear comparison start"
        } else {
            "Set as comparison start"
        };
        if ui.button(label).clicked() {
            action = Some(Intent::Mark(to.clone()));
        }
        if let Some(from) = marked.filter(|id| *id != to) {
            if ui.button(format!("Compare from {}", short(from))).clicked() {
                action = Some(Intent::Compare {
                    to: to.clone(),
                    merge_base: false,
                });
            }
            if ui
                .button(format!("Compare from merge base with {}", short(from)))
                .clicked()
            {
                action = Some(Intent::Compare {
                    to: to.clone(),
                    merge_base: true,
                });
            }
        }
        if action.is_some() {
            ui.close();
        }
    });
    if let Some(Detail::Compare {
        path: Some(file), ..
    }) = &view.review.here.detail
        && !data.bare
        && ui
            .button("Open in Editor")
            .hover_text("Open the current working file")
            .clicked()
    {
        action = Some(Intent::Editor {
            path: file.key,
            line: view.viewer.line(),
        });
    }
    action.map(Action::Review)
}

fn header_actions(
    ui: &mut Ui,
    view: &View,
    data: &GitSnapshot,
    choice: Option<&GitQuery>,
    range: Option<&Comparison>,
    header: &str,
) -> Option<Action> {
    let mut action = None;
    let caption = |ui: &mut Ui| {
        ui.add(Label::new(RichText::new(header).strong()).truncate())
            .hover_text(header);
    };
    let width = ui.available_width();
    let narrow = width < 460.0;
    if narrow {
        caption(ui);
    }
    let layout = egui::Layout::right_to_left(egui::Align::Center).with_main_wrap(narrow);
    ui.allocate_ui_with_layout(egui::vec2(width, 26.), layout, |ui| {
        if ui
            .add_enabled(view.preview.is_some(), Button::new("Copy"))
            .hover_text("Copy the received patch")
            .clicked()
            && let Some(patch) = &view.preview
        {
            patch.copy(ui);
        }
        if let Some(GitQuery::File { row, .. }) = choice {
            action = working(ui, data, view.generation, *row, view.viewer.line());
        } else if let Some(range) = range {
            action = history_actions(ui, view, data, range);
        }
        if !narrow {
            let size = egui::vec2(ui.available_width(), 26.);
            ui.allocate_ui_with_layout(
                size,
                egui::Layout::left_to_right(egui::Align::Center),
                caption,
            );
        }
    });
    action
}

fn explorer(ui: &mut Ui, view: &mut View, c: &ChromeColors, bare: bool) -> Option<Action> {
    let review = &mut view.review;
    if let Some(page) = review.explorer.as_deref() {
        return explore::draw(ui, page, c, bare, &mut review.paths, review.list_id, None)
            .map(Action::Review);
    }
    if view.error.is_none() {
        ui.spinner();
    }
    None
}

pub(super) fn draw(
    ui: &mut Ui,
    body: egui::Frame,
    view: &mut View,
    choice: Option<&GitQuery>,
    c: &ChromeColors,
    tab: witty_protocol::TabId,
    state: &mut super::write::State,
) -> Option<Action> {
    let data = &view.board.as_ref()?.data;
    let range = match choice {
        Some(GitQuery::Explore(_)) => {
            let bare = data.bare;
            return body.show(ui, |ui| explorer(ui, view, c, bare)).inner;
        }
        Some(GitQuery::History(_)) => return None,
        Some(GitQuery::File { .. }) => None,
        Some(GitQuery::Compare(q)) => Some(q.range.clone()),
        Some(GitQuery::Commit(row)) => Some(Comparison::commit(
            data.commits.get(*row as usize)?.oid.clone(),
        )),
        Some(GitQuery::Reference(row)) => Some(Comparison::commit(
            data.references.get(*row as usize)?.oid.clone()?,
        )),
        _ => {
            body.show(ui, |ui| {
                ui.colored_label(c.dim, "Select a file or commit to inspect its changes.")
            });
            return None;
        }
    };
    if let Some(range) = &range
        && range.from.is_none()
        && view.review.here.detail.is_none()
        && let Some(patch) = view.preview.as_ref()
        && let Some(summary) = patch
            .commit_header()
            .and_then(super::commit::Summary::parse)
    {
        // Reserve the entire bottom edge before insetting the scrollable content.
        let (action, raw) = summary.footer(ui, view, data, range, c, patch);
        if !raw {
            return body
                .show(ui, |ui| summary.body(ui, view, data, &range.to, c))
                .inner
                .or(action);
        }
        let header = title(view, data, range);
        if body
            .show(ui, |ui| {
                view.viewer
                    .draw(ui, patch, ("git-patch", &header, &range.to), c)
            })
            .inner
        {
            return choice.cloned().map(Action::Read);
        }
        return action;
    }
    body.show(ui, |ui| {
        patch_body(ui, view, choice, c, tab, state, range.as_ref())
    })
    .inner
}

fn patch_body(
    ui: &mut Ui,
    view: &mut View,
    choice: Option<&GitQuery>,
    c: &ChromeColors,
    tab: witty_protocol::TabId,
    state: &mut super::write::State,
    range: Option<&Comparison>,
) -> Option<Action> {
    let data = &view.board.as_ref()?.data;
    let header = if let Some(GitQuery::File { row, staged }) = choice {
        let file = &data.files[*row as usize];
        format!("{}  ·  {}", base(file, *staged), file.path)
    } else if let Some(range) = range {
        let caption = title(view, data, range);
        if let Some(Detail::Compare {
            path: Some(file), ..
        }) = &view.review.here.detail
        {
            format!("{}  ·  {caption}", file.label)
        } else {
            caption
        }
    } else {
        String::new()
    };
    let compact = ui.available_width() < 540. && matches!(choice, Some(GitQuery::File { .. }));
    let mut action = if compact {
        None
    } else {
        header_actions(ui, view, data, choice, range, &header)
    };
    if let Some(GitQuery::File { row, staged }) = choice {
        let cx = super::write::Context::new(tab, view, data, None, c);
        if compact {
            action = file_menu(ui, view, &cx, *row, *staged, &header, state);
        }
        if data.files[*row as usize].conflict {
            conflict(ui, &cx, *row);
        }
        ui.horizontal_wrapped(|ui| {
            if state.running
                || matches!(
                    view.pending,
                    Some((_, GitQuery::Refresh | GitQuery::Forget))
                )
            {
                ui.disable();
            }
            if !compact && let Some(i) = view.trees.file_actions(ui, state, &cx, *row, *staged) {
                action = Some(i.into());
            }
            if let Some(p) = &view.preview
                && let Some(i) = view.viewer.staging(ui, p, &cx)
            {
                action = Some(i.into());
            }
        });
    }
    if range.is_some() {
        ui.add_space(6.);
    } else {
        ui.separator();
    }
    if let Some(patch) = &view.preview {
        let key = ("git-patch", &header, range.map(|r| &r.to));
        if view.viewer.draw(ui, patch, key, c) {
            return choice.cloned().map(Action::Read);
        }
    } else if view.error.is_none() {
        ui.spinner();
    }
    action
}

fn conflict(ui: &mut Ui, cx: &super::write::Context<'_>, row: u32) {
    use witty_protocol::write::integration::Kind;
    let file = &cx.data.files[row as usize];
    let operation = cx.data.ongoing.as_ref();
    let c = cx.c;
    ui.add_space(4.);
    ui.colored_label(c.warn_text, "Unresolved conflict");
    ui.columns(2, |columns| {
        for (i, col) in columns.iter_mut().enumerate() {
            let title = match (operation.map(|o| o.kind), i) {
                (Some(Kind::Rebase), 0) => "Current · rebased work",
                (Some(Kind::Rebase), _) => "Incoming · replayed commit",
                (Some(Kind::Stash), 1) => "Incoming · stash",
                (Some(Kind::Revert), 1) => "Incoming · parent of reverted commit",
                (_, 0) => "Current",
                _ => "Incoming",
            };
            let id = if i == 0 {
                cx.data.head.as_ref()
            } else {
                operation
                    .filter(|o| o.kind != Kind::Revert)
                    .and_then(|o| o.target.as_ref())
            };
            egui::Frame::new()
                .fill(c.field)
                .stroke(egui::Stroke::new(1., c.divider))
                .inner_margin(10.)
                .corner_radius(4.)
                .show(col, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.label(egui::RichText::new(title).strong().color(c.strong));
                    ui.horizontal_wrapped(|ui| {
                        if let Some(oid) = id {
                            ui.monospace(short(oid)).hover_text(oid.as_str());
                        }
                        ui.label(match file.xy[i] {
                            b'A' => "Added",
                            b'D' => "Deleted",
                            _ => "Modified",
                        });
                    });
                });
        }
    });
    ui.label("Choose Resolve to compare both versions, take a side or edit the result.");
}

fn file_menu(
    ui: &mut Ui,
    view: &View,
    cx: &super::write::Context<'_>,
    row: u32,
    staged: bool,
    header: &str,
    state: &mut super::write::State,
) -> Option<Action> {
    let mut picked = None;
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 26.),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.menu_button("File actions", |ui| {
                if let Some(i) = view.trees.file_actions(ui, state, cx, row, staged) {
                    picked = Some(i.into());
                    ui.close();
                }
                if let Some(a) = working(ui, cx.data, cx.generation, row, view.viewer.line()) {
                    picked = Some(a);
                    ui.close();
                }
                if let Some(patch) = &view.preview
                    && ui.button("Copy").clicked()
                {
                    patch.copy(ui);
                    ui.close();
                }
            });
            ui.add(Label::new(RichText::new(header).strong()).truncate())
                .hover_text(header);
        },
    );
    picked
}
