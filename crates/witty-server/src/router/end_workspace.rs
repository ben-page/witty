//! A workspace that ends: ending one from any window (`EndWorkspace`, spec §5.2), and what the window that showed it
//! does, however it ended (`Effect::WorkspaceEnded`).

use witty_core::{Effect, WindowId, WorkspaceId};

use super::Router;

impl Router {
    /// `EndWorkspace` from connection `w`: notes the terminals' folders ([`observe_cwds`]), then applies
    /// `Model::end_workspace`. A window that showed the workspace does what [`workspace_ended`] decides. Unknown ids
    /// do nothing.
    ///
    /// [`observe_cwds`]: Router::observe_cwds
    /// [`workspace_ended`]: Router::workspace_ended
    pub(super) fn end_workspace(&mut self, w: WindowId, ws: WorkspaceId) {
        let Some(wk) = self.model.workspace(ws) else {
            return;
        };
        let terms = wk.terminals();
        tracing::info!(
            window = w.get(),
            workspace = ws.get(),
            "end workspace requested"
        );
        self.observe_cwds(&terms);
        let fx = self.model.end_workspace(ws, self.now.unix);
        self.apply(fx);
    }

    /// Workspace `workspace`, shown in `window`, ended: the model shows nothing there now. A window in switcher or
    /// single window mode shows the workspace detached most recently and stays open; the attach's effects are
    /// returned for [`apply`](Router::apply) to queue. A window in window mode, or with nothing detached to show,
    /// closes; a connection gone or marked overflowed takes no workspace and is left to be let go. Neither returns
    /// effects.
    pub(super) fn workspace_ended(
        &mut self,
        window: WindowId,
        workspace: WorkspaceId,
    ) -> Vec<Effect> {
        let switches = self
            .connections
            .get(window)
            .is_some_and(|c| c.shows().is_some() && c.prefs().window_mode.switches());
        let attached = switches
            .then(|| self.model.available_workspace(window))
            .flatten()
            .and_then(|d| Some((d, self.model.attach_window_to(window, d)?)));
        let Some((shown, fx)) = attached else {
            self.close_window(window);
            return Vec::new();
        };
        self.set_client_workspace(window, shown);
        // A drop from the window named a tab of the workspace that ended.
        self.cancel_drop_from(window);
        tracing::info!(
            window = window.get(),
            ended = workspace.get(),
            workspace = shown.get(),
            "workspace ended; its window shows the most recently detached one"
        );
        fx
    }
}

#[cfg(test)]
mod tests;
