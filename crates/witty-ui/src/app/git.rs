//! Interactive repository views. The server owns the tab, target and page. A window keeps only
//! the active and most recently hidden snapshots, plus selections and approvals for attached tabs.
//! The picker and toolbar live in `panel`, comparisons in `diff` and history in `graph`.
//! The `window` module tracks workspace changes and replies. The `prepare` module builds
//! patch rows off the render thread.
//! Navigation is in `review`. The `explore` module draws trees, file lists and blame.
//! The `write` module coordinates `stage`, `manage`, `remote` and `integration` actions.
//! History tools live in `rewrite` and `recovery`. Repository tools live in `extensions` and `local`.
//! GitHub and GitLab hosting views live in `hosting`.
//! Row actions live in `context`.
//! Shared list feedback is in `row`. The `state` module tracks requests and selection identities.

use std::collections::HashMap;
use std::time::Duration;

use egui::{Rect, Ui};
use witty_protocol::{
    ClientMsg, GitAnswer, GitOpen, GitPageView, GitQuery, GitSnapshot, LaunchCwd, LaunchPlace,
    LaunchSpec, TabContentView, TabId, TabView, TerminalId, WirePath, WorkspaceId, WorkspaceView,
};

use super::{ClientApp, icons};

mod context;
mod diff;
mod explore;
mod extensions;
mod graph;
mod hosting;
mod integration;
mod local;
mod manage;
mod panel;
mod prepare;
mod recovery;
mod remote;
mod review;
mod rewrite;
mod row;
mod stage;
mod state;
#[cfg(test)]
mod tests;
mod window;
mod write;

use state::View;

const REFRESH_SECS: f64 = 5.0;

#[derive(Default)]
pub(super) struct GitUi {
    workspace: Option<WorkspaceId>,
    active: Option<TabId>,
    views: HashMap<TabId, View>,
    edits: HashMap<write::Target, write::State>,
    serial: u64,
    queue: prepare::Queue,
    defaults: hosting::Defaults,
}

enum Action {
    Read(GitQuery),
    Write(Box<write::Intent>),
    Page(GitPageView),
    Inspect(u32),
    Review(review::Intent),
    Open(GitOpen, bool),
    Focus(TerminalId),
    Shell(WirePath),
    Issue(String),
    Hosting(witty_protocol::hosting::HostingQuery),
    OpenHostingUrl { url: String, host: String },
    LaunchCli(Vec<String>),
    PrefillClone(String),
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

    pub(super) fn hosting_result(
        &mut self,
        workspace: WorkspaceId,
        tab: TabId,
        request: u64,
        answer: witty_protocol::hosting::HostingAnswer,
    ) -> Option<ClientMsg> {
        if self.workspace != Some(workspace) {
            return None;
        }
        let view = self.views.get_mut(&tab)?;
        if view.hosting.pending.is_some_and(|p| p != request) {
            return None;
        }
        self.defaults.update(&answer);
        for view in self.views.values_mut() {
            view.hosting.defaults = self.defaults.clone();
        }
        let view = self.views.get_mut(&tab)?;
        let in_repo = view.board.is_some();
        let next = view.hosting.receive(request, answer, in_repo)?;
        self.serial += 1;
        let req_id = self.serial;
        view.hosting.pending = Some(req_id);
        Some(ClientMsg::Hosting {
            workspace,
            tab,
            request: req_id,
            query: Box::new(next),
        })
    }

    fn draw(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        mirror: &crate::mirror::Mirror,
        colors: &crate::chrome::ChromeColors,
        home: Option<&str>,
        enabled: bool,
    ) -> Option<Action> {
        let tab = self.active?;
        let view = self.views.get_mut(&tab)?;
        match self.queue.poll(ui.ctx(), &mut view.preparing) {
            Ok(Some(patch)) => {
                view.preview = Some(patch);
                view.patch_id = view.preparing_id.take();
            }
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
        let state = self
            .edits
            .entry((self.workspace?, tab, view.folder.clone()))
            .or_default();
        let action = ui
            .scope_builder(
                egui::UiBuilder::new().max_rect(area).id_salt(("git", tab)),
                |ui| {
                    ui.set_clip_rect(area.intersect(ui.clip_rect()));
                    if !enabled {
                        ui.disable();
                    }
                    let action = panel::draw(ui, mirror, tab, view, colors, state, home);
                    if enabled && let Some(a) = state.overlay(ui, tab, view, colors, home) {
                        return Some(a);
                    }
                    action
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
        if (state.active() && (state.recovered || view.board.is_some()))
            || view.viewer.picking()
            || (view.board.is_some()
                && (egui::Popup::is_any_open(ui.ctx()) || ui.input(|i| i.pointer.any_down())))
        {
            return None;
        }
        if focused
            && view.authorized
            && view.pending.is_none()
            && view.board.is_some()
            && state.background.is_some()
        {
            // The server starts its five-minute interval when the reviewed fetch
            // finishes. Include a little slack for different clock resolution.
            let next = *state.next_fetch.get_or_insert(now + 305.);
            if now >= next {
                return Some(write::Intent::Control(witty_protocol::write::Command::Tick).into());
            }
            ui.ctx()
                .request_repaint_after(Duration::from_secs_f64(next - now));
        }
        if focused && view.authorized && view.error.is_none() && view.pending.is_none() {
            ui.ctx().request_repaint_after(Duration::from_secs_f64(
                (view.refresh_deadline() - now).clamp(0.25, REFRESH_SECS),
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
        if let Some(folder) = self
            .git
            .active
            .and_then(|tab| self.git.views.get_mut(&tab)?.review.folder.take())
            && enabled
        {
            use super::link_worker::{Job, OPEN_TIMEOUT, Open, Origin};
            self.link_worker.send(Job::Open {
                open: Open::Path {
                    path: folder.into_string(),
                    kind: witty_preview::FileKind::Folder,
                    deadline: std::time::Instant::now() + OPEN_TIMEOUT,
                },
                origin: Origin::Link,
            });
        }
        if let Some((source, file, line)) = self.git.editor()
            && enabled
        {
            self.open_git_file(source, &file, line);
        }
        let (Some(workspace), Some(tab)) = (self.git.workspace, self.git.active) else {
            return;
        };
        let workspace = witty_core::WorkspaceId::from(workspace);
        let preferred = self
            .client_state
            .workspaces
            .get(&workspace)
            .and_then(|p| p.git_sidebar_width);
        if let Some(view) = self.git.views.get_mut(&tab) {
            view.sidebar.width = preferred;
            view.review
                .paths
                .branches
                .set_sort(self.client_state.tree_sort);
        }
        let action = self.git.draw(
            ui,
            area,
            &self.mirror,
            &self.chrome,
            self.profiles.home.as_deref(),
            enabled,
        );
        if let Some(view) = self.git.views.get(&tab) {
            self.keep_tree_sort(view.review.paths.branches.sort());
        }
        if let Some(width) = self.git.views.get(&tab).and_then(|v| v.sidebar.width)
            && preferred != Some(width)
        {
            self.client_state
                .workspaces
                .entry(workspace)
                .or_default()
                .git_sidebar_width = Some(width);
            self.save_client_state(move |s| {
                s.workspaces.entry(workspace).or_default().git_sidebar_width = Some(width);
            });
        }
        if let Some(action) = action {
            self.git_action(action, ui.input(|i| i.time));
        }
    }

    fn open_issue(&mut self, url: String) {
        use super::link_worker::{Job, Open, Origin};
        if url.starts_with("https://") {
            self.link_worker.send(Job::Open {
                open: Open::Url(url),
                origin: Origin::Link,
            });
        }
    }

    fn open_hosting_url(&mut self, url: String, host: &str) {
        use super::link_worker::{Job, Open, Origin};
        if let Ok(expected) = witty_core::hosting::HostName::parse(host)
            && witty_core::hosting::validate_browser_url(&url, &expected)
        {
            self.link_worker.send(Job::Open {
                open: Open::Url(url),
                origin: Origin::Link,
            });
        }
    }

    #[allow(clippy::too_many_lines)] // Exhaustive dispatch over Git tab UI actions.
    fn git_action(&mut self, action: Action, now: f64) {
        let (Some(workspace), Some(tab)) = (self.git.workspace, self.git.active) else {
            return;
        };
        let Some(view) = self.git.views.get_mut(&tab) else {
            return;
        };
        let msg = match action {
            Action::Issue(url) => return self.open_issue(url),
            Action::OpenHostingUrl { url, host } => return self.open_hosting_url(url, &host),
            Action::PrefillClone(url) => {
                let state = self
                    .git
                    .edits
                    .entry((workspace, tab, view.folder.clone()))
                    .or_default();
                state.remote.start_clone_with_url(url);
                self.ctx.request_repaint();
                return;
            }
            Action::LaunchCli(argv) => {
                let command = witty_protocol::WireVec::cut(
                    argv.into_iter()
                        .map(witty_protocol::WireText::cut)
                        .collect(),
                );
                ClientMsg::Launch {
                    spec: LaunchSpec {
                        command,
                        shell_integration: false,
                        ..LaunchSpec::default()
                    },
                    place: LaunchPlace::NewTab,
                }
            }
            Action::Hosting(query) => {
                self.git.serial += 1;
                let request = self.git.serial;
                if matches!(
                    query,
                    witty_protocol::hosting::HostingQuery::CheckoutPullRequest { .. }
                ) {
                    let generation = view.generation;
                    let folder = view.folder.clone();
                    let state = self.git.edits.entry((workspace, tab, folder)).or_default();
                    state.begin_hosting_checkout(request, generation);
                }
                view.hosting.pending = Some(request);
                self.ctx.request_repaint();
                ClientMsg::Hosting {
                    workspace,
                    tab,
                    request,
                    query: Box::new(query),
                }
            }
            Action::Write(intent) => {
                if let Some(message) = self.git.send_intent(*intent) {
                    self.send(message);
                    self.ctx.request_repaint();
                }
                return;
            }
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
                target: view.open_target(target),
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
