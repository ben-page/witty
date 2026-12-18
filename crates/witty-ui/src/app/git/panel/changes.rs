//! Each pane has its own scroll position and a fixed header. A partially staged path
//! gets two independent rows with different comparisons and staging commands.
//! The `tree` module flattens expanded folders for virtual scrolling.
mod tree;
use super::super::{
    manage, row, stage,
    state::{Board, Change, Group},
};
use super::{Action, detail, write};
use egui::{Align, Layout, Panel, ScrollArea, Ui};
pub(in crate::app::git) use tree::Tree;

pub(super) fn draw(
    ui: &mut Ui,
    b: &Board,
    cx: &write::Context<'_>,
    state: &mut write::State,
    trees: &mut [Tree; 2],
) -> Option<Action> {
    let split = b
        .changes
        .partition_point(|change| change.group != Group::Staged);
    let (unstaged, staged) = b.changes.split_at(split);
    let height = ui.available_height();
    let mut picked = None;
    Panel::top(("unstaged", cx.tab))
        .resizable(true)
        .default_size(height * 0.5)
        .size_range(70.0..=(height - 102.0).max(70.0))
        .frame(egui::Frame::NONE.inner_margin(egui::Margin {
            bottom: 8,
            ..Default::default()
        }))
        .show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            picked = pane(ui, b, cx, state, unstaged, false, &mut trees[0]);
        });
    ui.add_space(9.);
    pane(ui, b, cx, state, staged, true, &mut trees[1]).or(picked)
}

fn pane(
    ui: &mut Ui,
    b: &Board,
    cx: &write::Context<'_>,
    state: &mut write::State,
    rows: &[Change],
    staged: bool,
    tree: &mut Tree,
) -> Option<Action> {
    let title = if staged { "Staged" } else { "Unstaged" };
    let mut picked = None;
    ui.horizontal_wrapped(|ui| {
        let heading = egui::RichText::new(format!("{title}   {}", rows.len()))
            .color(cx.c.strong)
            .strong()
            .size(14.);
        ui.add(egui::Label::new(heading).sense(egui::Sense::click()))
            .context_menu(|ui| {
                if ui
                    .add_enabled(!state.active(), egui::Button::new("Choose files…"))
                    .clicked()
                {
                    state.stage.choose(cx);
                    ui.close();
                }
            });
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            picked = ui
                .add_enabled_ui(!state.active(), |ui| stage::State::bulk(ui, cx, staged))
                .inner
                .map(Action::from);
        });
    });
    ui.separator();
    if rows.is_empty() {
        ui.weak(if b.changes.is_empty() && !staged {
            "Working tree clean"
        } else if staged {
            "No staged files"
        } else {
            "No unstaged files"
        });
        return picked;
    }
    tree.load(&b.data, rows, cx.generation);
    let mut toggle = None;
    ScrollArea::vertical()
        .id_salt(("files", cx.tab, title))
        .auto_shrink([false, false])
        .show_rows(ui, 26., tree.entries.len(), |ui, range| {
            for entry in &tree.entries[range] {
                let change = &rows[entry.index];
                let path = b.data.files[change.row as usize].path.as_str();
                let mut rect = ui.allocate_space(egui::vec2(ui.available_width(), 26.)).1;
                rect.set_left(rect.left() + f32::from(entry.depth) * 13.);
                if let Some(end) = entry.folder {
                    let prefix = &path[..end];
                    let response = ui.interact(
                        rect,
                        ui.scope_id().with((staged, prefix)),
                        egui::Sense::click(),
                    );
                    row::background(ui, &response, false, cx.c);
                    row::chevron(
                        ui,
                        rect.left_center() + egui::vec2(10., 0.),
                        !tree.collapsed(prefix),
                        cx.c,
                    );
                    let name = prefix.rsplit('/').next().unwrap_or(prefix);
                    crate::line_text::paint(
                        ui.painter(),
                        name,
                        rect.left() + 23.,
                        rect.right() - 5.,
                        rect.center().y,
                        (&egui::FontId::proportional(13.), cx.c.strong),
                    );
                    if response.on_hover_text(prefix).clicked() {
                        toggle = Some(prefix);
                    }
                } else {
                    let name = path
                        .splitn(usize::from(entry.depth) + 1, '/')
                        .last()
                        .unwrap_or(path);
                    picked = file(ui, b, cx, state, change, rect, name).or(picked.take());
                }
            }
        });
    if let Some(path) = toggle {
        tree.toggle(path);
    }
    picked
}

fn file(
    ui: &mut Ui,
    b: &Board,
    cx: &write::Context<'_>,
    state: &mut write::State,
    change: &Change,
    cell: egui::Rect,
    leaf: &str,
) -> Option<Action> {
    let mut picked = None;
    let (generation, selected, c) = (cx.generation, cx.selected.as_ref(), cx.c);
    let group = change.group;

    let file = &b.data.files[change.row as usize];
    let code = if file.conflict {
        'U'
    } else {
        char::from(file.xy[usize::from(group != Group::Staged)])
    };
    let q = change.query();
    let name = file.original.as_ref().map_or_else(
        || file.path.to_string(),
        |from| format!("{from} → {}", file.path),
    );
    let color = match code {
        'A' | '?' => c.status_text.done,
        'U' | 'D' => c.error_text,
        _ => c.text,
    };
    let id = ui.scope_id().with((group.label(), file.path.as_str()));
    let response = ui.interact(cell, id, egui::Sense::click());
    row::file(
        ui,
        &response,
        selected == Some(&q),
        code,
        if file.original.is_some() { &name } else { leaf },
        color,
        c,
    );
    response.context_menu(|ui| {
        if let Some(intent) = state.file(ui, cx, change.row, group == Group::Staged) {
            picked = Some(intent.into());
            ui.close();
        }
        if let Some(action) = detail::working(ui, &b.data, generation, change.row, None) {
            picked = Some(action);
            ui.close();
        }
    });
    let response = response.on_hover_text(name);
    if response.double_clicked() && !state.active() && !file.conflict {
        return stage::State::toggle(cx, change.row, group == Group::Staged).map(Action::from);
    }
    if response.clicked() {
        return Some(Action::Read(q));
    }
    picked
}

pub(super) fn footer(
    ui: &mut Ui,
    cx: &write::Context<'_>,
    state: &mut write::State,
) -> Option<Action> {
    let mut picked = None;
    let conflicts = cx.data.files.iter().any(|f| f.conflict);
    ui.add_enabled_ui(!state.active(), |ui| {
        let tall = ui.available_height() >= 112.;
        state.stage.message(ui, cx, tall);
        ui.horizontal(|ui| {
            state.stage.amend(ui, cx);
            if ui.available_width() > 305. && ui.button("Choose files…").clicked() {
                state.stage.choose(cx);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let label = state.stage.commit_label(cx);
                if ui
                    .add_enabled(
                        !conflicts,
                        egui::Button::new(egui::RichText::new(label).color(cx.c.accent_text))
                            .fill(cx.c.accent),
                    )
                    .on_disabled_hover_text("Resolve conflicts before committing.")
                    .clicked()
                {
                    picked = state.stage.compose().map(Action::from);
                }
                if ui
                    .add_enabled(!conflicts, egui::Button::new("Stash…"))
                    .clicked()
                {
                    state.manage.open(cx, manage::Page::Save, None);
                }
            });
        });
    });
    picked
}
