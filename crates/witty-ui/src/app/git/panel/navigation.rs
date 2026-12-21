//! Shared full-height sidebar and compact popup. The page tabs stay above the scrolling lists.
//! Worktree gestures live in `worktrees`, repository lists in `references`.

use std::fmt::Write as _;

use egui::{Popup, PopupCloseBehavior, ScrollArea, Ui};
use witty_protocol::{GitPageView, GitSnapshot, TabContentView, TabId, TerminalId, TerminalView};

use super::super::context::{self, Group};
use super::super::icons::Icon;
use super::{Action, ChromeColors, row};
use crate::mirror::Mirror;

mod references;
mod worktrees;
pub(in crate::app::git) use references::Lists;

#[allow(clippy::struct_excessive_bools)] // Independent visibility and disclosure toggles.
pub(in crate::app::git) struct Sidebar {
    pub visible: bool,
    pub width: Option<u16>,
    pub(super) popup: bool,
    worktrees: bool,
    sections: references::Sections,
    pub(in crate::app::git) terminals: bool,
    pub(in crate::app::git) hosting: bool,
    filter: String,
    click: Option<worktrees::Click>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            visible: true,
            width: None,
            popup: false,
            worktrees: true,
            sections: references::Sections::default(),
            terminals: false,
            hosting: false,
            filter: String::new(),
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
    pub hosting_badge: Option<usize>,
    pub hosting_discovered: bool,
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
            context::popup(&response, self.c, |ui| {
                action = context::folder(ui, self.state, self.commands, group);
            });
        }
        action
    }
    pub fn source(&self) -> Option<TerminalId> {
        let ws = self.mirror.workspace()?;
        let TabContentView::Git {
            source: Some(id), ..
        } = ws.tabs.get(ws.active_tab as usize)?.content
        else {
            return None;
        };
        entries(self.mirror, self.data)
            .find(|(t, _, _)| t.id == id)
            .map(|(t, _, _)| t.id)
    }

    pub fn popup(
        &mut self,
        ui: &mut Ui,
        state: &mut Sidebar,
        button: &egui::Response,
        wide: bool,
        blocked: bool,
    ) -> Option<Action> {
        let mut open = state.popup ^ button.clicked();
        let mut action = None;
        let height = (ui.ctx().content_rect().height() - button.rect.bottom() - 22.0).max(120.0);
        Popup::from_response(button)
            .style(crate::chrome::menu_styles(ui.ctx(), self.c).popup)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .open_bool(&mut open)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.set_width(260.0_f32.min(ui.ctx().content_rect().width() - 24.0));
                ui.set_max_height(height);
                ScrollArea::vertical()
                    .id_salt("git-more")
                    .max_height(height)
                    .show(ui, |ui| {
                        if self.page == GitPageView::Browser {
                            super::toolbar::more_actions(ui, self.data, &mut action);
                            return;
                        }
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
                            let was = (state.terminals, state.hosting);
                            // Leave space for commands even in a repository with many refs.
                            action = ui
                                .scope(|ui| {
                                    ui.set_max_height((height * 0.45).clamp(248., 360.));
                                    self.draw(ui, state)
                                })
                                .inner;
                            if was != (state.terminals, state.hosting) {
                                ui.close();
                            }
                            ui.separator();
                        }
                        if let Some(t) = self.source()
                            && ui.button("Go to Terminal").clicked()
                        {
                            action = Some(Action::Focus(t));
                        }
                        super::toolbar::more_actions(ui, self.data, &mut action);
                        action = self
                            .state
                            .tools(ui, self.commands, blocked)
                            .or(action.take());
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
        ui.spacing_mut().item_spacing.y = 0.0;
        if ui
            .add_enabled_ui(!data.bare, |ui| {
                row::page(
                    ui,
                    "Working Copy",
                    Some(data.files.len()),
                    !state.terminals && !state.hosting && self.page == GitPageView::Changes,
                    c,
                )
            })
            .inner
            .clicked()
        {
            state.terminals = false;
            state.hosting = false;
            action = Some(Action::Page(GitPageView::Changes));
        }
        if row::page(
            ui,
            "History",
            None,
            !state.terminals && !state.hosting && self.page == GitPageView::History,
            c,
        )
        .clicked()
        {
            state.terminals = false;
            state.hosting = false;
            action = Some(Action::Page(GitPageView::History));
        }
        let count = entries(self.mirror, data).count();
        if row::page(
            ui,
            "Terminals",
            Some(count),
            state.terminals && !state.hosting,
            c,
        )
        .clicked()
        {
            state.terminals = true;
            state.hosting = false;
        }
        let badge = self.hosting_badge.filter(|&n| n > 0);
        if row::page(ui, "Hosting", badge, state.hosting, c).clicked() {
            state.hosting = true;
            state.terminals = false;
            if !self.hosting_discovered {
                action = Some(Action::Hosting(
                    witty_protocol::hosting::HostingQuery::Discover,
                ));
            }
        }
        let (_, divider) = ui.allocate_space(egui::vec2(ui.available_width(), 22.));
        ui.painter().hline(
            divider.x_range(),
            divider.center().y,
            egui::Stroke::new(1., c.divider),
        );
        crate::chrome::text_field(
            ui,
            self.c,
            egui::TextEdit::singleline(&mut state.filter)
                .hint_text("Filter repository…")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.);
        let filter = state.filter.trim().to_lowercase();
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
                if state.worktrees || !filter.is_empty() {
                    action = self
                        .worktrees(ui, &mut state.click, &filter)
                        .or(action.take());
                } else {
                    state.click = None;
                }
                action = self
                    .references(ui, &mut state.sections, &filter)
                    .or(action.take());
            });
        action
    }
}
fn matches_filter(s: &str, filter: &str) -> bool {
    filter.is_empty() || s.to_lowercase().contains(filter)
}

/// Match the live tab title while keeping split panes individually selectable.
fn entries<'a>(
    mirror: &'a Mirror,
    data: &'a GitSnapshot,
) -> impl Iterator<Item = (&'a TerminalView, &'a str, Option<usize>)> {
    mirror.workspace().into_iter().flat_map(move |ws| {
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
        panes.chain(scratch).filter_map(move |(id, title, pane)| {
            let t = mirror.statuses().get(&id)?;
            let ctx = t.context.as_ref()?;
            (ctx.worktree.as_ref().unwrap_or(&ctx.repo) == &data.root).then_some((t, title, pane))
        })
    })
}

pub(super) fn terminals(
    ui: &mut Ui,
    mirror: &Mirror,
    data: &GitSnapshot,
    c: &ChromeColors,
    home: Option<&str>,
) -> Option<Action> {
    let mut action = None;
    let ws = mirror.workspace()?;
    let source = match ws.tabs.get(ws.active_tab as usize)?.content {
        TabContentView::Git { source, .. } => source,
        TabContentView::Terminals { .. } => None,
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong("Worktree terminals");
        if ui.button("New Terminal Here").clicked() {
            action = Some(Action::Shell(data.root.clone()));
        }
    });
    ui.label(format!(
        "{}  ·  {}",
        data.branch,
        crate::home_path::shorten(&data.root, home)
    ));
    ui.separator();
    if entries(mirror, data).next().is_none() {
        ui.weak("No terminals in this worktree");
    }
    ScrollArea::vertical().show(ui, |ui| {
        for (t, title, pane) in entries(mirror, data) {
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
            let response = row::navigation(ui, id, title, &detail, Some(t.id) == source, c);
            context::popup(&response, c, |ui| {
                if ui.button("Go to Terminal").clicked() {
                    action = Some(Action::Focus(t.id));
                    ui.close();
                }
                if ui.button("New Terminal Here").clicked() {
                    action = Some(Action::Shell(data.root.clone()));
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
    });
    action
}
