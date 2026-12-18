//! Interactive repository views. The server owns the tab, target and page. A window keeps only
//! the active board and patch, plus the selection and approval state of tabs still attached here.
//! The picker and toolbar live in `panel`, comparisons in `diff` and history in `graph`.
//! The `prepare` module builds patch rows off the render thread.
//! Navigation is in `review`. The `explore` module draws trees, file lists and blame.
//! Shared list feedback is in `row`. The `state` module tracks requests and selection identities.

use std::collections::HashMap;
use std::time::Duration;

use egui::{Rect, Ui};
use witty_protocol::{
    ClientMsg, GitAnswer, GitOpen, GitPageView, GitQuery, GitSnapshot, LaunchCwd, LaunchPlace,
    LaunchSpec, TabContentView, TabId, TabView, TerminalId, WirePath, WorkspaceId, WorkspaceView,
};

use super::ClientApp;

mod diff;
mod explore;
mod graph;
mod panel;
mod prepare;
mod review;
mod row;
mod state;
#[cfg(test)]
mod tests;

use state::View;

const REFRESH_SECS: f64 = 5.0;

#[derive(Default)]
pub(super) struct GitUi {
    workspace: Option<WorkspaceId>,
    active: Option<TabId>,
    views: HashMap<TabId, View>,
    serial: u64,
    queue: prepare::Queue,
}

enum Action {
    Read(GitQuery),
    Page(GitPageView),
    Inspect(u32),
    Review(review::Intent),
    Open(GitOpen, bool),
    Focus(TerminalId),
    Shell(WirePath),
}

impl GitUi {
    /// Accept only checked absolute local files inside the exact active board.
    pub(super) fn editor_root(
        &self,
        workspace: WorkspaceId,
        tab: TabId,
        generation: u64,
        file: &str,
    ) -> Option<WirePath> {
        if self.workspace != Some(workspace)
            || self.active != Some(tab)
            || !witty_core::git::valid_folder(file)
        {
            return None;
        }
        let view = self.views.get(&tab)?;
        let data = &view.board.as_ref()?.data;
        if !view.authorized || view.generation != generation || data.bare {
            return None;
        }
        let relative = std::path::Path::new(file)
            .strip_prefix(data.root.as_str())
            .ok()?;
        (!relative.as_os_str().is_empty()).then(|| data.root.clone())
    }

    fn editor(&mut self) -> Option<(super::links::Source, String, Option<u32>)> {
        let tab = self.active?;
        let view = self.views.get_mut(&tab)?;
        let (file, line) = view.review.editor.take()?;
        let source = super::links::Source::Git {
            workspace: self.workspace?,
            tab,
            generation: view.generation,
        };
        Some((source, file, line))
    }

    pub(super) fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// The server may ignore a read during takeover. Drop the outstanding selection and fetch
    /// a fresh snapshot after an abort. An unanswered approval remains unapproved.
    pub(super) fn pause(&mut self) {
        if let Some(view) = self.active.and_then(|id| self.views.get_mut(&id)) {
            view.leave();
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(super) fn reconcile(&mut self, ws: &WorkspaceView) {
        if self.workspace != Some(ws.id) {
            self.active = None;
            self.views.clear();
            self.workspace = Some(ws.id);
        }
        if !self.views.is_empty() {
            self.views.retain(|tab, v| {
                ws.tabs
                    .iter()
                    .find(|t| t.id == *tab)
                    .is_some_and(|t| v.reconcile(t))
            });
        }
        let active = ws
            .tabs
            .get(ws.active_tab as usize)
            .filter(|t| matches!(t.content, TabContentView::Git { .. }));
        let id = active.map(|t| t.id);
        if self.active != id {
            if let Some(old) = self.active.and_then(|i| self.views.get_mut(&i)) {
                old.leave();
            }
            self.active = id;
        }
        if let Some(tab) = active
            && let std::collections::hash_map::Entry::Vacant(entry) = self.views.entry(tab.id)
            && let Some(view) = View::new(tab)
        {
            entry.insert(view);
        }
    }

    pub(super) fn result(
        &mut self,
        ws: WorkspaceId,
        tab: TabId,
        id: u64,
        answer: GitAnswer,
    ) -> Option<&GitSnapshot> {
        if self.workspace == Some(ws)
            && self.active == Some(tab)
            && let Some(view) = self.views.get_mut(&tab)
            && let Some((_, query)) = view.pending.take_if(|(request, _)| *request == id)
        {
            let fresh = matches!(answer, GitAnswer::Snapshot(_));
            view.receive(id, &query, answer);
            if fresh {
                return Some(&view.board.as_ref()?.data);
            }
        }
        None
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        mirror: &crate::mirror::Mirror,
        colors: &crate::chrome::ChromeColors,
        enabled: bool,
    ) -> Option<Action> {
        let tab = self.active?;
        let view = self.views.get_mut(&tab)?;
        match self.queue.poll(ui.ctx(), &mut view.preparing) {
            Ok(Some(patch)) => view.preview = Some(patch),
            Ok(None) => {}
            Err(()) => view.error = Some("Could not prepare the diff. Refresh to retry.".into()),
        }
        let now = ui.input(|i| i.time);
        let focused = enabled && super::window_has_focus(ui.ctx());
        if !focused {
            view.sidebar.dismiss();
        }
        if let Some(wait) = view.remaining(now) {
            ui.ctx().request_repaint_after(wait);
        }
        let action = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(area).id_salt(("git", tab)),
                |ui| {
                    ui.set_clip_rect(area.intersect(ui.clip_rect()));
                    if !enabled {
                        ui.disable();
                    }
                    panel::draw(ui, mirror, tab, view, colors)
                },
            )
            .inner;
        if enabled && action.is_some() {
            view.sidebar.dismiss();
            view.queued = None;
            return action;
        }
        if enabled
            && view.pending.is_none()
            && let Some(intent) = view.queued.take()
        {
            return Some(Action::Review(intent));
        }
        if focused
            && view.authorized
            && view.error.is_none()
            && !(view.page() == GitPageView::History && view.review.moved)
        {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(
                (view.refresh_at - now).clamp(0.25, REFRESH_SECS),
            ));
        }
        view.next_read(now, focused).map(Action::Read)
    }
}

impl ClientApp {
    pub(super) fn git_pane(&mut self, ui: &mut Ui, area: Rect) {
        if !self.git.is_active() {
            return;
        }
        // Scratch is laid over Git. A click outside it returns text input to the Git widgets.
        if self.scratch_has_keyboard()
            && let Some(pos) = ui.input(|i| {
                i.pointer
                    .any_pressed()
                    .then(|| i.pointer.interact_pos())
                    .flatten()
            })
            && area.contains(pos)
            && self.mirror.scratch_rect().is_none_or(|r| !r.contains(pos))
        {
            self.drop_scratch_keyboard();
        }
        let enabled = self.overview.is_none()
            && !self.dialog.is_open()
            && !self.scratch_has_keyboard()
            && self.is_live()
            && !self.upgrade.holds_input();
        if let Some(notice) = self
            .git
            .active
            .and_then(|tab| self.git.views.get_mut(&tab)?.notice.take())
        {
            self.show_notice(notice);
        }
        if let Some((source, file, line)) = self.git.editor()
            && enabled
        {
            self.open_git_file(source, &file, line);
        }
        if let Some(action) = self.git.draw(ui, area, &self.mirror, &self.chrome, enabled) {
            self.git_action(action, ui.input(|i| i.time));
        }
    }

    fn git_action(&mut self, action: Action, now: f64) {
        let (Some(workspace), Some(tab)) = (self.git.workspace, self.git.active) else {
            return;
        };
        let Some(view) = self.git.views.get_mut(&tab) else {
            return;
        };
        let msg = match action {
            Action::Read(query) => {
                if view.wait_for_refresh(&query) {
                    self.ctx.request_repaint();
                    return;
                }
                view.choose(&query);
                let query = view.configured(query);
                self.git.serial += 1;
                let request = self.git.serial;
                let generation = if matches!(query, GitQuery::Approve(_)) {
                    0
                } else {
                    view.generation
                };
                view.start(request, &query, now);
                ClientMsg::GitRead {
                    workspace,
                    tab,
                    request,
                    generation,
                    query,
                }
            }
            Action::Review(intent) => {
                let before = view.page();
                let query = view.navigate(intent);
                self.ctx.request_repaint();
                if let Some(q) = query {
                    self.git_action(Action::Read(q), now);
                    return;
                }
                if view.page() == before {
                    return;
                }
                ClientMsg::GitPage {
                    tab,
                    page: view.page(),
                }
            }
            Action::Inspect(row) => {
                view.inspect(row);
                self.ctx.request_repaint();
                ClientMsg::GitPage {
                    tab,
                    page: GitPageView::History,
                }
            }
            Action::Page(page) => {
                view.switch(page);
                self.ctx.request_repaint();
                ClientMsg::GitPage { tab, page }
            }
            Action::Open(target, another) => ClientMsg::OpenGit {
                workspace,
                target,
                another,
            },
            Action::Focus(term) => {
                if let Some(s) = self
                    .mirror
                    .workspace()
                    .and_then(|w| w.scratch.as_ref())
                    .filter(|s| s.term == term)
                {
                    if s.shown {
                        self.give_keyboard(term);
                        return;
                    }
                    ClientMsg::ToggleScratch
                } else {
                    ClientMsg::Focus { term }
                }
            }
            Action::Shell(path) => ClientMsg::Launch {
                spec: LaunchSpec {
                    cwd: LaunchCwd::Path(path),
                    shell_integration: true,
                    ..LaunchSpec::default()
                },
                place: LaunchPlace::NewTab,
            },
        };
        self.send(msg);
    }
}
