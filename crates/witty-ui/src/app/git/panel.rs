//! Git tab layout. The navigation column collapses on small screens. Changes and history
//! use the same patch pane, with a list-to-preview switch when the window is narrow.
//! The `commit` module renders revision metadata and refs.
//! The `changes` module draws Working Copy. Repository controls are in `toolbar`. Actions for each comparison are in `detail`. History tabs are in `inspector`.
//! The `picker` collects approval. The `navigation` module connects worktrees and terminals.

use super::{Action, graph, review::Intent, row, state::View, write};
use crate::chrome::ChromeColors;
use egui::{Frame, Margin, Panel, Ui};
use witty_protocol::{GitPageView, GitQuery, TabId};

mod changes;
mod commit;
pub(super) use commit::refs;
mod detail;
mod inspector;
mod navigation;
mod picker;
mod toolbar;

pub(super) use changes::{Paths, Tree};
use navigation::Navigation;
pub(super) use navigation::{Lists, Sidebar};

const COMPACT: f32 = 595.0;
const SIDEBAR: f32 = 875.0;

fn frame(_c: &ChromeColors, fill: egui::Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(Margin::symmetric(12, 10))
}

pub(super) fn draw(
    ui: &mut Ui,
    mirror: &crate::mirror::Mirror,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
    state: &mut write::State,
    home: Option<&str>,
) -> Option<Action> {
    ui.painter().rect_filled(ui.max_rect(), 0.0, c.field);
    let style = ui.style_mut();
    style.visuals.override_text_color = Some(c.text);
    style.visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1., c.divider);
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1., c.button_edge);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1., c.link_text);
    style.visuals.widgets.inactive.bg_fill = c.button;
    style.visuals.widgets.hovered.bg_fill = c.button_hover;
    style.visuals.selection.bg_fill = c.selection;
    style.visuals.extreme_bg_color = c.field;
    style.spacing.item_spacing = egui::vec2(8., 4.);
    style.spacing.indent = row::INDENT;
    style.interaction.resize_grab_radius_side = 6.;
    style.visuals.window_corner_radius = 4.into();
    style.visuals.window_stroke = egui::Stroke::new(1., c.divider);
    style.spacing.button_padding = egui::vec2(9.0, 5.0);
    if view.board.is_none() {
        if (view.authorized || !view.checked) && view.error.is_none() {
            ui.centered_and_justified(Ui::spinner);
            return None;
        }
        return picker::draw(ui, mirror.workspace()?, tab, view, c, state, home);
    }
    let action = toolbar(ui, mirror, tab, view, c, state);
    if view.page() == GitPageView::Browser {
        return egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(c.field))
            .show(ui, |ui| {
                let Some(selection) = view.selected() else {
                    ui.centered_and_justified(|ui| ui.weak("No commits to browse"));
                    return None;
                };
                inspector::draw(ui, view, Some(&selection), c, tab, state)
            })
            .inner
            .or(action);
    }
    contents(ui, mirror, tab, view, c, state, home).or(action)
}

/// egui remembers a panel per tab, including automatic clamps. Keep the workspace's
/// preferred width authoritative, and accept the panel's new size when a drag ends.
fn sidebar(
    ui: &mut Ui,
    nav: &mut Navigation<'_>,
    sidebar: &mut Sidebar,
    width: f32,
) -> Option<Action> {
    use egui::containers::panel::PanelState;
    let salt = "git-sidebar";
    let id = ui.scope_id().with(salt);
    let range = 184.0..=width * 0.32;
    let preferred = f32::from(sidebar.width.unwrap_or(350)).clamp(*range.start(), *range.end());
    if PanelState::load(ui.ctx(), id).is_some_and(|p| (p.size().x - preferred).abs() > 1.) {
        ui.data_mut(|data| data.remove::<PanelState>(id));
    }
    let action = Panel::left(salt)
        .default_size(preferred)
        .size_range(range)
        .resizable(true)
        .frame(frame(nav.c, nav.c.git_panel))
        .show(ui, |ui| nav.draw(ui, sidebar))
        .inner;
    if let Some(size) = PanelState::load(ui.ctx(), id)
        && (size.size().x - preferred).abs() > 1.
        && !ui.input(|i| i.pointer.any_down())
    {
        // A width is a positive number of logical points, saturated to the stored range.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let points = size.size().x.round() as u16;
        sidebar.width = Some(points);
    }
    action
}

fn toolbar(
    ui: &mut Ui,
    mirror: &crate::mirror::Mirror,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
    state: &mut write::State,
) -> Option<Action> {
    let board = view.board.as_ref()?;
    let data = &board.data;
    let mut action = None;
    let width = ui.available_width();
    let background = state.background.clone();
    let commands = write::Context::new(
        tab,
        view,
        data,
        view.review.here.commit.as_ref(),
        background.as_deref(),
        c,
    );
    let page = view.page();
    let mut nav = Navigation {
        commands: &commands,
        state,
        data,
        lists: &board.lists,
        marked: view.review.marked.as_ref(),
        tab,
        page,
        hosting_badge: view.hosting.unread_badge,
        hosting_discovered: view.hosting.discovered,
        mirror,
        c,
    };
    // Allocate the full height first. All repository status and actions belong
    // to the remaining content column, even when the summary wraps.
    let wide = width >= SIDEBAR;
    if wide && view.sidebar.visible && page != GitPageView::Browser {
        action = sidebar(ui, &mut nav, &mut view.sidebar, width);
    }

    Panel::top(("git-toolbar", tab))
        .resizable(false)
        .show_separator_line(false)
        .frame(frame(c, c.git_panel))
        .show(ui, |ui| {
            let busy = matches!(
                view.pending,
                Some((_, GitQuery::Refresh | GitQuery::Forget))
            );
            let controls = toolbar::Controls {
                wide,
                blocked: busy,

                busy: view.pending.is_some() || view.preparing.is_some(),
                review: &view.review,
                error: view.error.as_deref(),
            };
            if let Some(a) = controls.draw(ui, &mut nav, &mut view.sidebar, &mut view.compact_patch)
            {
                action = Some(a);
            }
            if page != GitPageView::Browser {
                action = nav.state.buttons(ui, &commands, busy).or(action.take());
            }
            if view.review.moved && matches!(page, GitPageView::History | GitPageView::Browser) {
                ui.colored_label(
                    c.warn_text,
                    "Repository refs changed. Choose Refresh to see the latest history.",
                );
            }
        });
    action
}

#[allow(clippy::too_many_lines)] // Switches between Hosting, Terminals, History, and Working Copy panes.
fn contents(
    ui: &mut Ui,
    mirror: &crate::mirror::Mirror,
    tab: TabId,
    view: &mut View,
    c: &ChromeColors,
    state: &mut write::State,
    home: Option<&str>,
) -> Option<Action> {
    let compact = ui.available_width() < COMPACT;
    let board = view.board.as_ref()?;
    let data = &board.data;
    if view.sidebar.hosting {
        return egui::CentralPanel::default()
            .frame(Frame::new().fill(c.field))
            .show(ui, |ui| {
                super::hosting::views::draw(ui, tab, &mut view.hosting, data, c, compact, home)
            })
            .inner;
    }
    if view.sidebar.terminals {
        return egui::CentralPanel::default()
            .frame(frame(c, c.field))
            .show(ui, |ui| navigation::terminals(ui, mirror, data, c, home))
            .inner;
    }
    let page = view.page();
    let selection = view.selected();
    let mut picked = None;
    if compact && page == GitPageView::Changes {
        picked = footer(ui, tab, view, c, state);
    }
    if !compact || !view.compact_patch {
        let cx = write::Context {
            tab,
            data,
            c,
            generation: view.generation,
            selected: selection.clone(),
            commit: view.review.here.commit.as_ref(),
            patch: view.patch_id,
            home,
            background: None,
        };
        let mut list = |ui: &mut Ui| {
            if page == GitPageView::History {
                if matches!(selection, Some(GitQuery::History(_))) {
                    if view.error.is_none() {
                        ui.spinner();
                    }
                    return;
                }
                let input = graph::Input {
                    data,
                    page: view.review.page.as_deref(),
                    selected: view.review.here.commit.as_deref(),
                    pair: view.review.pair(),
                    marked: view.review.marked.as_deref(),
                    reveal: std::mem::take(&mut view.reveal),
                    inspector: view.review.inspector(),
                };
                picked = graph::draw(ui, &mut view.history, input, &cx, state);
            } else {
                picked = changes::draw(ui, board, &cx, state, &mut view.trees).or(picked.take());
            }
        };
        if compact {
            egui::CentralPanel::default()
                .frame(frame(c, c.field))
                .show(ui, list);
        } else if page == GitPageView::History {
            let h = ui.available_height();
            let graph = Panel::top(("git-history", tab))
                .resizable(true)
                .default_size(h * 0.44)
                .size_range(76.0..=(h - 184.0).max(76.0))
                .frame(frame(c, c.field))
                .show(ui, |ui| {
                    // The spinner, an empty search and a full page all keep the user's divider.
                    ui.set_min_height(ui.available_height());
                    list(ui);
                });
            handle(ui, graph.response.rect, c);
        } else {
            Panel::left(("git-paths", tab))
                .resizable(true)
                .default_size(280.0)
                .size_range(210.0..=(ui.available_width() * 0.48).max(210.0))
                .frame(frame(c, c.field).inner_margin(0.))
                .show(ui, list);
        }
    }
    if !compact && page == GitPageView::Changes {
        picked = footer(ui, tab, view, c, state).or(picked);
    }
    if !compact || view.compact_patch {
        let body = if page == GitPageView::History && view.review.here.commit.is_some() {
            Frame::new().fill(c.field)
        } else {
            frame(c, c.field)
        };
        egui::CentralPanel::default().frame(body).show(ui, |ui| {
            let result = if page == GitPageView::History {
                inspector::draw(ui, view, selection.as_ref(), c, tab, state)
            } else {
                detail::draw(ui, Frame::NONE, view, selection.as_ref(), c, tab, state)
            };
            if let Some(action) = result {
                picked = Some(action);
            }
        });
    }
    if matches!(picked, Some(Action::Read(_))) && !view.trees.selecting() {
        view.compact_patch = true;
    }
    picked
}

fn footer(
    ui: &mut Ui,
    tab: TabId,
    view: &View,
    c: &ChromeColors,
    state: &mut write::State,
) -> Option<Action> {
    let data = &view.board.as_ref()?.data;
    let cx = write::Context::new(tab, view, data, None, None, c);
    let h = ui.available_height();
    Panel::bottom(("git-message", tab))
        .resizable(true)
        .default_size(152.)
        .size_range(78.0..=(h - 160.0).max(78.))
        .frame(frame(c, c.git_panel))
        .show(ui, |ui| {
            ui.set_min_height(ui.available_height());
            changes::footer(ui, &cx, state)
        })
        .inner
}

fn handle(ui: &Ui, rect: egui::Rect, c: &ChromeColors) {
    let center = rect.center_bottom();
    ui.painter().rect_filled(
        egui::Rect::from_center_size(center - egui::vec2(0., 1.5), egui::vec2(38., 3.)),
        2.,
        c.button_edge,
    );
}
