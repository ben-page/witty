//! The right-click menus of tabs, panes and the scratch terminal, built from
//! rows of the command table.

use std::borrow::Cow;

use egui::{Button, Checkbox, Ui};

use super::list_scroll;
use super::opening::Opening;
use crate::chrome::MenuStyles;
use crate::command::{
    Command, CommandId, Offer, PanelItem, SwitcherEntry, WindowFacts, WorkspaceChoice,
};
use crate::uncut::{Uncut, whole_tooltip};
use crate::workspaces::entry_label;

/// Apply the window's menu style before egui builds the popup frame and its submenus.
pub(crate) fn show_context_menu(
    response: &egui::Response,
    colors: &crate::chrome::ChromeColors,
    contents: impl FnOnce(&mut Ui, &MenuStyles),
) {
    if !super::popup_wanted(response, egui::Popup::default_response_id(response)) {
        return;
    }
    let styles = crate::chrome::menu_styles(&response.ctx, colors);
    egui::Popup::context_menu(response)
        .style(styles.popup.clone())
        .show(|ui| contents(ui, &styles));
}

/// A submenu of a context menu that lists what the window has (profiles,
/// workspaces), so its rows scroll when taller than the window.
/// Styled like the menu it opens from: egui gives a context menu's
/// submenus its own menu style otherwise.
fn list_submenu(ui: &mut Ui, label: &str, styles: &MenuStyles, add_contents: impl FnOnce(&mut Ui)) {
    egui::containers::menu::SubMenuButton::new(label)
        .config(styles.config())
        .ui(ui, |ui| {
            list_scroll::list_rows(ui, true, Opening::DOWN, |ui, _| add_contents(ui));
        });
}

/// The destinations of a move: every workspace but this window's, then New
/// Workspace. Returns the one picked, if any. A hovered workspace whose name
/// was cut shows it whole.
fn workspace_choices(ui: &mut Ui, workspaces: &[SwitcherEntry]) -> Option<WorkspaceChoice> {
    let mut picked = None;
    let mut others = workspaces.iter().filter(|e| !e.here).peekable();
    let any = others.peek().is_some();
    for e in others {
        let label = entry_label(e);
        let row = ui.button(label.text);
        if label.cut {
            whole_tooltip(&row, Uncut::Workspace(e.id), || {
                Some(Cow::Borrowed(&e.name))
            });
        }
        if row.clicked() {
            picked = Some(WorkspaceChoice::Existing(e.id));
        }
    }
    if any {
        ui.separator();
    }
    if ui.button("New Workspace").clicked() {
        picked = Some(WorkspaceChoice::New);
    }
    picked
}

/// The label of an activity panel's menu item: its spec's, saying so when
/// the panel is open but its terminal is too narrow to show it.
pub(super) fn panel_item_label(panel: PanelItem) -> String {
    let label = CommandId::ToggleActivityPanel.spec().label;
    if panel.open && panel.too_narrow {
        format!("{label} (terminal too narrow)")
    } else {
        label.to_owned()
    }
}

/// A row of a context menu.
#[derive(Clone, Copy)]
enum Row {
    /// Shell mark navigation and quick selection.
    Shell,
    /// A table command, by its context-menu text (its spec's `short`, else
    /// its label): left out when not offered, disabled when it cannot act.
    Command(CommandId),
    /// The target terminal's activity panel, checked while it is open.
    ActivityPanel,
    /// A line between groups.
    Separator,
    /// Directional commands for the clicked pane.
    Directions(&'static str, [CommandId; 4]),
    /// A submenu: split the target pane with each profile.
    SplitWithProfile,
    /// A submenu: where the target tab can move.
    MoveTabToWorkspace,
    /// A submenu: where the target pane can move (disabled for a
    /// workspace's only terminal).
    MovePaneToWorkspace,
}

use CommandId as C;
use Row::{Command as Id, Separator as Sep};

/// The tab menu: close, close the others, rename, move; its focused
/// terminal's activity panel; the Tab markers legend.
const TAB_MENU: &[Row] = &[
    Id(C::CloseTab),
    Id(C::CloseOtherTabs),
    Id(C::RenameTab),
    Id(C::MoveTabToNewWindow),
    Row::MoveTabToWorkspace,
    Sep,
    Row::ActivityPanel,
    Sep,
    Id(C::ShowTabMarkers),
];

/// The pane menu: copy and paste; split; promote and move; its activity
/// panel; close.
const PANE_MENU: &[Row] = &[
    Id(C::Copy),
    Id(C::Paste),
    Id(C::PasteRaw),
    Row::Shell,
    Sep,
    Id(C::OpenGit),
    Id(C::SplitRight),
    Id(C::SplitDown),
    Row::SplitWithProfile,
    Id(C::ZoomPane),
    Id(C::StackWith),
    Id(C::FloatPane),
    Id(C::PinPane),
    Id(C::DockPane),
    Row::Directions(
        "Focus Pane",
        [C::FocusLeft, C::FocusRight, C::FocusUp, C::FocusDown],
    ),
    Row::Directions(
        "Swap Pane",
        [C::SwapLeft, C::SwapRight, C::SwapUp, C::SwapDown],
    ),
    Id(C::PromotePane),
    Row::MovePaneToWorkspace,
    Row::ActivityPanel,
    Sep,
    Id(C::ClosePane),
];

/// The scratch terminal's menu: copy and paste; promote it, hide it.
const SCRATCH_MENU: &[Row] = &[
    Id(C::Copy),
    Id(C::Paste),
    Id(C::PasteRaw),
    Row::Shell,
    Sep,
    Id(C::OpenGit),
    Id(C::PromoteScratch),
    Id(C::ToggleScratch),
];

/// Omit unavailable commands and grey out disabled ones, including inside Shell.
fn command_button(ui: &mut Ui, id: CommandId, cx: &WindowFacts<'_>) -> Option<Command> {
    let Offer { spec, command } = id.offer(cx)?;
    let text = spec.short.unwrap_or(spec.label);
    if ui
        .add_enabled(command.is_some(), Button::new(text))
        .clicked()
    {
        command
    } else {
        None
    }
}

/// Draws a context menu's `rows` for the facts `cx` aims at what was
/// clicked; `styles` style its submenus. Returns the command picked.
fn context_menu(
    ui: &mut Ui,
    rows: &[Row],
    cx: &WindowFacts<'_>,
    styles: &MenuStyles,
) -> Option<Command> {
    let mut picked = None;
    for row in rows {
        match *row {
            Row::Command(id) => {
                if let Some(command) = command_button(ui, id, cx) {
                    picked = Some(command);
                }
            }
            Row::Directions(title, items) => list_submenu(ui, title, styles, |ui| {
                for id in items {
                    if let Some(Offer { spec, command }) = id.offer(cx)
                        && ui
                            .add_enabled(command.is_some(), Button::new(spec.label))
                            .clicked()
                    {
                        picked = command;
                    }
                }
            }),
            Row::Shell => {
                egui::containers::menu::SubMenuButton::new("Shell")
                    .config(styles.config())
                    .ui(ui, |ui| {
                        for id in [
                            C::PreviousPrompt,
                            C::NextPrompt,
                            C::PreviousFailedCommand,
                            C::ScrollCommandToTop,
                            C::SelectCommandOutput,
                            C::CopyLastOutput,
                            C::QuickSelect,
                        ] {
                            if let Some(command) = command_button(ui, id, cx) {
                                picked = Some(command);
                            }
                        }
                    });
            }
            Row::ActivityPanel => {
                let Some(Offer { command, .. }) = C::ToggleActivityPanel.offer(cx) else {
                    continue;
                };
                let panel = cx.activity_panel;
                let mut checked = panel.open;
                let check = Checkbox::new(&mut checked, panel_item_label(panel));
                // Its box in a fill its mark reads on.
                let clicked = ui
                    .scope(|ui| {
                        styles.check.apply(ui.style_mut());
                        ui.add_enabled(command.is_some(), check).clicked()
                    })
                    .inner;
                if clicked {
                    ui.close();
                    picked = command;
                }
            }
            Row::Separator => {
                ui.separator();
            }
            Row::SplitWithProfile => list_submenu(ui, "Split with Profile", styles, |ui| {
                for (i, p) in cx.profiles.iter().enumerate() {
                    let command = cx.split_with_profile(i);
                    let text = crate::profiles::item_text(p);
                    if ui
                        .add_enabled(command.is_some(), Button::new(text))
                        .clicked()
                    {
                        picked = command;
                    }
                }
            }),
            Row::MoveTabToWorkspace => {
                let tab = cx.movable_tab();
                ui.add_enabled_ui(tab.is_some(), |ui| {
                    list_submenu(ui, "Move to Workspace", styles, |ui| {
                        let choice = workspace_choices(ui, cx.workspaces);
                        if let (Some(tab), Some(c)) = (tab, choice) {
                            picked = Some(Command::MoveTabToWorkspace(tab, c));
                        }
                    });
                });
            }
            Row::MovePaneToWorkspace => {
                let pane = cx.movable_pane();
                ui.add_enabled_ui(pane.is_some(), |ui| {
                    list_submenu(ui, "Move Pane to Workspace", styles, |ui| {
                        let choice = workspace_choices(ui, cx.workspaces);
                        if let (Some(t), Some(c)) = (pane, choice) {
                            picked = Some(Command::MovePaneToWorkspace(t, c));
                        }
                    });
                });
            }
        }
    }
    picked
}

/// The right-click menu of a tab, for the facts aimed at it (`active_tab`
/// the tab, `focused` its focused terminal). Move to New Window is left out
/// in single window mode; what needs a second tab is disabled.
pub fn tab_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, TAB_MENU, facts, styles)
}

/// The right-click menu of a pane, for the facts aimed at it (`focused` and
/// `key_target` the pane). Promote Pane to Tab is disabled for its tab's
/// only terminal, Move Pane to Workspace for its workspace's.
pub fn pane_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, PANE_MENU, facts, styles)
}

/// The right-click menu of the scratch terminal (no activity panel), for
/// the facts aimed at it (`key_target` the scratch terminal).
pub fn scratch_menu(ui: &mut Ui, facts: &WindowFacts<'_>, styles: &MenuStyles) -> Option<Command> {
    context_menu(ui, SCRATCH_MENU, facts, styles)
}
