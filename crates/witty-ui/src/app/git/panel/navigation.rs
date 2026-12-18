//! Shared full-height sidebar and compact popup. The page tabs stay above the scrolling lists.
//! Worktree gestures live in `worktrees`, repository lists in `references`.

use std::fmt::Write as _;

use egui::{Popup, PopupCloseBehavior, ScrollArea, Ui};
use witty_protocol::{GitPageView, GitSnapshot, TabContentView, TabId, TerminalId, TerminalView};

use super::super::context::{self, Group};
use super::{Action, ChromeColors, row};
use crate::mirror::Mirror;

mod references;
mod worktrees;
pub(in crate::app::git) use references::Lists;

#[allow(clippy::struct_excessive_bools)] // Independent visibility and disclosure toggles.
pub(in crate::app::git) struct Sidebar {
    pub visible: bool,
    pub(super) popup: bool,
    worktrees: bool,
    sections: references::Sections,
    terminals: bool,
    click: Option<worktrees::Click>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            visible: true,
            popup: false,
            worktrees: true,
            sections: references::Sections::default(),
            terminals: true,
            click: None,
        }
    }
}

impl Sidebar {
    pub fn dismiss(&mut self) {
        self.click = None;
        self.popup = false;
    }
}

pub(super) struct Navigation<'a> {
    pub commands: &'a super::write::Context<'a>,
    pub state: &'a mut super::write::State,
    pub data: &'a GitSnapshot,
    pub lists: &'a Lists,
    pub marked: Option<&'a witty_protocol::review::Oid>,
    pub tab: TabId,
    pub page: GitPageView,
    pub mirror: &'a Mirror,
    pub c: &'a ChromeColors,
}

impl Navigation<'_> {
    fn section(
        &mut self,
        ui: &mut Ui,
        label: &str,
        count: usize,
        open: &mut bool,
        group: Group,
    ) -> Option<Action> {
        let response = row::section(ui, label, count, open, self.c);
        let mut action = None;
        if !self.state.active() {
            response
                .context_menu(|ui| action = context::folder(ui, self.state, self.commands, group));
        }
        action
    }
    fn matches(&self, id: TerminalId) -> Option<&TerminalView> {
        self.mirror.statuses().get(&id).filter(|t| {
            t.context
                .as_ref()
                .is_some_and(|ctx| ctx.worktree.as_ref().unwrap_or(&ctx.repo) == &self.data.root)
        })
    }

    pub fn source(&self) -> Option<TerminalId> {
        let ws = self.mirror.workspace()?;
        let TabContentView::Git {
            source: Some(id), ..
        } = ws.tabs.get(ws.active_tab as usize)?.content
        else {
            return None;
        };
        self.matches(id).map(|t| t.id)
    }

    pub fn popup(
        &mut self,
        ui: &mut Ui,
        state: &mut Sidebar,
        button: &egui::Response,
        wide: bool,
    ) -> Option<Action> {
        let mut open = state.popup ^ button.clicked();
        let mut action = None;
        let height = (ui.ctx().content_rect().height() - button.rect.bottom() - 22.0).max(120.0);
        Popup::from_response(button)
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(260.0_f32.min(ui.ctx().content_rect().width() - 24.0));
                ui.set_max_height(height);
                ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                    if wide {
                        if ui
                            .button(if state.visible {
                                "Hide Navigation"
                            } else {
                                "Show Navigation"
                            })
                            .clicked()
                        {
                            state.visible = !state.visible;
                            ui.close();
                        }
                    } else {
                        action = self.draw(ui, state);
                        ui.separator();
                    }
                    if let Some(t) = self.source()
                        && ui.button("Go to Terminal").clicked()
                    {
                        action = Some(Action::Focus(t));
                    }
                    super::toolbar::more_actions(ui, self.data, &mut action);
                });
                if action.is_some() {
                    ui.close();
                }
            });
        state.popup = open;
        if !wide && !open {
            state.click = None;
        }
        action
    }

    pub fn draw(&mut self, ui: &mut Ui, state: &mut Sidebar) -> Option<Action> {
        let mut action = None;
        let data = self.data;
        let c = self.c;
        ui.spacing_mut().item_spacing.y = 2.0;
        if ui
            .add_enabled_ui(!data.bare, |ui| {
                row::page(
                    ui,
                    "Working Copy",
                    Some(data.files.len()),
                    self.page == GitPageView::Changes,
                    c,
                )
            })
            .inner
            .clicked()
        {
            action = Some(Action::Page(GitPageView::Changes));
        }
        if row::page(ui, "History", None, self.page == GitPageView::History, c).clicked() {
            action = Some(Action::Page(GitPageView::History));
        }
        ui.separator();
        ScrollArea::vertical()
            .id_salt("git-tree")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                action = self
                    .section(
                        ui,
                        "Worktrees",
                        data.worktrees.len(),
                        &mut state.worktrees,
                        Group::Worktrees,
                    )
                    .or(action.take());
                if state.worktrees {
                    action = self.worktrees(ui, &mut state.click).or(action.take());
                } else {
                    state.click = None;
                }
                action = self.references(ui, &mut state.sections).or(action.take());
                action = self.terminals(ui, &mut state.terminals).or(action.take());
            });
        action
    }

    /// Use the very same title as the tab strip. One tab can have several matching
    /// panes, which remain individually selectable even when the title is shared.
    fn terminals(&self, ui: &mut Ui, open: &mut bool) -> Option<Action> {
        let ws = self.mirror.workspace()?;
        let source = self.source();
        let entries = || {
            let panes = ws.tabs.iter().flat_map(|tab| {
                crate::command::tab_terms(tab)
                    .enumerate()
                    .map(move |(index, id)| {
                        (
                            id,
                            tab.title.as_str(),
                            (tab.nodes().len() > 1).then_some(index + 1),
                        )
                    })
            });
            let scratch = ws
                .scratch
                .as_ref()
                .map(|s| (s.term, "Scratch Terminal", None));
            panes
                .chain(scratch)
                .filter_map(|(id, title, pane)| Some((self.matches(id)?, title, pane)))
        };
        let mut action = None;
        row::section(ui, "Terminals", entries().count(), open, self.c).context_menu(|ui| {
            if ui.button("New Terminal Here").clicked() {
                action = Some(Action::Shell(self.data.root.clone()));
                ui.close();
            }
        });
        if *open {
            for (t, title, pane) in entries() {
                let mut detail = crate::status::marker(t.status)
                    .map_or("Idle", |m| m.label)
                    .to_owned();
                if let Some(n) = pane {
                    let _ = write!(detail, " · pane {n}");
                }
                if Some(t.id) == source {
                    detail.push_str(" · source");
                }
                let id = ui.scope_id().with(("terminal", t.id));
                let response = row::navigation(ui, id, title, &detail, false, self.c);
                response.context_menu(|ui| {
                    if ui.button("Go to Terminal").clicked() {
                        action = Some(Action::Focus(t.id));
                        ui.close();
                    }
                    if ui.button("New Terminal Here").clicked() {
                        action = Some(Action::Shell(self.data.root.clone()));
                        ui.close();
                    }
                });
                if response
                    .on_hover_text(format!("{title}\n{detail}"))
                    .clicked()
                {
                    action = Some(Action::Focus(t.id));
                }
            }
            if ui.button("New Terminal Here").clicked() {
                action = Some(Action::Shell(self.data.root.clone()));
            }
        }
        action
    }
}
