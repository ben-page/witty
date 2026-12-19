//! Each pane has its own scroll position and a fixed header. A partially staged path
//! gets two independent rows with different comparisons and staging commands.
//! The `tree` module flattens expanded folders for virtual scrolling.
mod tree;
use super::super::{
    manage, row, stage,
    state::{Board, Change, Group},
};
use super::{Action, detail, write};
use egui::{Align, Layout, Panel, Ui};
pub(in crate::app::git) use tree::Tree;

#[derive(Default)]
pub(in crate::app::git) struct Paths {
    panes: [Tree; 2],
    filter: String,
    flat: bool,
}

pub(super) fn draw(
    ui: &mut Ui,
    b: &Board,
    cx: &write::Context<'_>,
    state: &mut write::State,
    paths: &mut Paths,
) -> Option<Action> {
    let split = b
        .changes
        .partition_point(|change| change.group != Group::Staged);
    let (unstaged, staged) = b.changes.split_at(split);
    ui.spacing_mut().item_spacing.y = 0.;
    let mut changed = false;
    if ui.available_height() > 200. || !paths.filter.is_empty() {
        egui::Frame::new().inner_margin(6.).show(ui, |ui| {
            ui.horizontal(|ui| {
                changed = ui
                    .add(
                        egui::TextEdit::singleline(&mut paths.filter)
                            .hint_text("Filter files…")
                            .desired_width((ui.available_width() - 64.).max(48.)),
                    )
                    .changed();
                if ui
                    .button(if paths.flat { "Tree" } else { "List" })
                    .clicked()
                {
                    paths.flat = !paths.flat;
                    changed = true;
                }
            });
        });
    }
    let filter = paths.filter.trim().to_lowercase();
    for (tree, rows) in paths.panes.iter_mut().zip([unstaged, staged]) {
        if changed {
            tree.invalidate();
        }
        tree.load(
            rows.iter()
                .map(|r| b.data.files[r.row as usize].path.as_str()),
            cx.generation,
            &filter,
            paths.flat,
        );
    }
    let height = ui.available_height();
    let mut picked = None;
    let split = Panel::top(("unstaged", cx.tab))
        .resizable(true)
        .default_size(height * 0.5)
        .size_range(70.0..=(height - 102.0).max(70.0))
        .frame(egui::Frame::NONE)
        .show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            picked = pane(ui, b, cx, state, unstaged, false, &mut paths.panes[0]);
        });
    let edge = split.response.rect;
    let hover = ui.rect_contains_pointer(egui::Rect::from_x_y_ranges(
        edge.x_range(),
        edge.bottom() - 5. ..=edge.bottom() + 5.,
    ));
    ui.painter().hline(
        edge.x_range(),
        edge.bottom(),
        egui::Stroke::new(2., if hover { cx.c.accent } else { cx.c.button_edge }),
    );
    pane(ui, b, cx, state, staged, true, &mut paths.panes[1]).or(picked)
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
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(8, 5))
        .fill(cx.c.card_header)
        .stroke(egui::Stroke::new(1., cx.c.divider))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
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
        });
    ui.add_space(3.);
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
    let path = |index: usize| b.data.files[rows[index].row as usize].path.as_str();
    tree.show(
        ui,
        ("files", cx.tab, title),
        cx.c,
        path,
        |ui, index, rect, leaf| {
            picked = file(ui, b, cx, state, &rows[index], rect, leaf).or(picked.take());
        },
    );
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
        |from| format!("{from} to {}", file.path),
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
        super::super::context::popup(ui, |ui| {
            if let Some(intent) = state.file(ui, cx, change.row, group == Group::Staged) {
                picked = Some(intent.into());
                ui.close();
            }
            ui.separator();
            if let Some(action) = detail::working(ui, &b.data, generation, change.row, None) {
                picked = Some(action);
                ui.close();
            }
            ui.separator();
            if ui.button("Copy relative path").clicked() {
                ui.ctx().copy_text(file.path.to_string());
                ui.close();
            }
            if ui.button("Copy full path").clicked() {
                ui.ctx().copy_text(format!(
                    "{}/{}",
                    b.data.root.trim_end_matches('/'),
                    file.path
                ));
                ui.close();
            }
        });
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
