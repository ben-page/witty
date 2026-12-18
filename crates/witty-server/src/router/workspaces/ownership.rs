//! Window membership of inactive workspaces and explicit directory bindings.

use witty_core::{ContextFolder, Effect, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, LaunchSpec, ServerMsg, WindowModeView, WirePath};

use super::{Router, model_launch};

impl Router {
    pub(super) fn unassigned_count(&self) -> usize {
        self.model
            .workspaces()
            .filter(|wk| wk.shown_in.is_none() && wk.parked_in.is_none())
            .count()
    }

    pub(super) fn has_directory_binding(&self, repo: &witty_core::RepoId) -> bool {
        self.model
            .repo_workspace(repo)
            .and_then(|id| self.model.workspace(id))
            .is_some_and(|wk| wk.directory.is_some())
    }

    pub(in crate::router) fn places_by_folder(&self, w: WindowId) -> bool {
        self.auto_on(w) || self.model.workspaces().any(|wk| wk.directory.is_some())
    }

    pub(in crate::router) fn create_workspace_in(
        &mut self,
        w: WindowId,
        directory: WirePath,
        name: Option<&str>,
        launch: Option<&LaunchSpec>,
    ) {
        if !std::path::Path::new(directory.as_str()).is_absolute() || directory.contains('\0') {
            self.connections
                .send(w, ServerMsg::notice("Choose an absolute directory path."));
            return;
        }
        if self.refuse_detach(w) {
            return;
        }
        let (ws, mut fx) = self.model.workspace_in(
            directory.as_str().to_owned(),
            launch.map_or_default(model_launch),
            self.now.unix,
        );
        if let Some(name) = name {
            self.model.rename_workspace(ws, name.to_owned());
        }
        let id = self.placement.directory_probe(ws);
        self.context
            .probe(id, ContextFolder::as_given(directory.into_string()));
        // Attach before spawning so the requesting window receives any start error.
        if self.connections.delivery_mode(w) == Some(WindowModeView::Window) {
            self.apply(fx);
            if self.model.workspace(ws).is_some() {
                self.open_window(w, ws, None);
            }
        } else {
            if let Some(cur) = self.connections.workspace_of(w) {
                let terms = self.connections.terms_of(w);
                self.observe_cwds(&terms);
                self.cancel_drop_from(w);
                if let Some((_, changed)) = self.model.switch_window(w, ws, self.now.unix) {
                    self.model.park_workspace(cur, w);
                    self.set_client_workspace(w, ws);
                    fx.extend(changed);
                }
            } else {
                self.attach_empty_window(w, &AttachTo::Workspace(ws.into()), None);
            }
            self.apply(fx);
        }
    }

    /// When the source ends and the destination has no other owner, follow the tab directly.
    /// Otherwise normal retirement will select a sibling workspace or close the source window.
    pub(super) fn follow_last_tab(&mut self, to: WorkspaceId, mut fx: Vec<Effect>) -> Vec<Effect> {
        let Some(window) = fx.iter().find_map(|e| match e {
            Effect::WorkspaceEnded { window, .. } => Some(*window),
            _ => None,
        }) else {
            return fx;
        };
        if self.connections.shows(window).is_some()
            && self
                .model
                .workspace(to)
                .is_some_and(|wk| wk.parked_in.is_none_or(|w| w == window))
            && self.model.attach_window_to(window, to).is_some()
        {
            self.cancel_drop_from(window);
            self.set_client_workspace(window, to);
            // The move already refreshes the destination.
            fx.retain(|e| !matches!(e, Effect::WorkspaceEnded { .. }));
        }
        fx
    }

    fn siblings(&self, w: WindowId) -> Vec<WorkspaceId> {
        self.model
            .detached()
            .iter()
            .copied()
            .filter(|id| {
                self.model
                    .workspace(*id)
                    .is_some_and(|wk| wk.parked_in == Some(w))
            })
            .collect()
    }

    /// Move the workspace itself. No tabs are recreated and the requesting window keeps its other workspaces.
    pub(in crate::router) fn move_workspace(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        new_window: bool,
    ) {
        if self.connections.delivery_mode(w) != Some(WindowModeView::Switcher)
            || self.refuse_detach(w)
        {
            return;
        }
        let Some(wk) = self.model.workspace(ws) else {
            return;
        };
        let owner = wk.shown_in.or(wk.parked_in);
        if new_window != (owner == Some(w)) {
            return;
        }
        if let Some(from) = wk.shown_in {
            let replacement = self.siblings(from).last().copied();
            if (new_window && replacement.is_none()) || self.refuse_detach(from) {
                return;
            }
            self.cancel_drop_from(from);
            let terms = self.connections.terms_of(from);
            self.observe_cwds(&terms);
            self.model.unassign_workspace(ws, self.now.unix);
            if let Some(next) = replacement
                && let Some(fx) = self.model.attach_window_to(from, next)
            {
                self.set_client_workspace(from, next);
                self.apply(fx);
            } else {
                self.close_window(from);
            }
        } else {
            self.model.unassign_workspace(ws, self.now.unix);
        }
        if new_window {
            self.open_window(w, ws, None);
            self.publish_workspaces();
        } else {
            self.switch_workspace(w, &AttachTo::Workspace(ws.into()), None);
        }
    }

    /// Config reloads reach the windows in different turns. Wait for agreement before
    /// closing any of them, and never hide the work of an interrupted upgrade.
    fn combine_windows(&mut self, fallback: WindowId) {
        let windows = self.connections.window_ids();
        if windows.iter().any(|&id| {
            self.connections.delivery_mode(id) != Some(WindowModeView::Single)
                || self.connections.must_stay_visible(id)
        }) {
            return;
        }
        let keep = self
            .connections
            .last_focused_window()
            .filter(|id| windows.contains(id))
            .unwrap_or(fallback);
        for window in windows {
            if window != keep {
                self.cancel_drop_from(window);
                let terms = self.connections.terms_of(window);
                self.observe_cwds(&terms);
                self.model.detach_window(window, self.now.unix);
                self.close_window(window);
            }
        }
        for ws in self.model.detached().to_vec() {
            self.model.park_workspace(ws, keep);
        }
        self.overview.mark_stale();
        self.publish_workspaces();
    }

    pub(super) fn change_window_mode(&mut self, w: WindowId, mode: WindowModeView) {
        if mode == WindowModeView::Single {
            self.combine_windows(w);
        } else if mode == WindowModeView::Window {
            let siblings = self.siblings(w);
            self.model.release_workspaces(w);
            for ws in siblings {
                self.open_window(w, ws, None);
            }
            self.publish_workspaces();
        }
    }
}
