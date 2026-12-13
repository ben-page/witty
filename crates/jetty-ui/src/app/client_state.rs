//! Saving the client state (`client-state.json`: the scratch terminal's
//! height, the Overview's layout) off the UI thread. Every window process
//! shares the file, so a save applies its one change to what the file holds
//! then, never this window's whole copy: another window's change survives.

use std::sync::Arc;
use std::thread;

use jetty_core::{ClientState, OverviewLayout, StoreError};
use jetty_protocol::ClientMsg;

use super::ClientApp;
use super::scratch::save_logged;

/// `change` applied to the `stored` state (the default when it could not be
/// read: the store has moved a corrupt file aside, or the file is a newer
/// version's, which then refuses the save).
pub(super) fn merged(
    stored: Result<ClientState, StoreError>,
    change: impl FnOnce(&mut ClientState),
) -> ClientState {
    let mut state = stored.unwrap_or_default();
    change(&mut state);
    state
}

impl ClientApp {
    /// The scratch terminal's height, as `fraction` of the area, for this
    /// window now; an edge drag saves it when it ends (`edge_drag_ended`).
    pub(super) fn set_scratch_height(&mut self, fraction: f32) {
        self.client_state = self.client_state.with_scratch_height(fraction);
    }

    /// Keeps `layout` as the Overview's and saves it, when it differs from
    /// the layout kept.
    pub(super) fn keep_overview_layout(&mut self, layout: OverviewLayout) {
        if layout != self.client_state.overview {
            self.client_state.overview = layout;
            self.save_client_state(move |s| s.overview = layout);
        }
    }

    /// Flips Jetty mode for the whole app: keeps it for the next window's
    /// start (saved off the render thread), and tells the server, which
    /// sends it to every window.
    pub(super) fn toggle_jetty_mode(&mut self) {
        let on = !self.jetty_mode;
        self.set_jetty_mode(on);
        self.client_state.jetty_mode = on;
        self.save_client_state(move |s| s.jetty_mode = on);
        self.send(ClientMsg::SetJettyMode { on });
    }

    /// Saves the client state on a short-lived thread (the UI never touches
    /// the filesystem or waits on it): `change` applied to what the file
    /// holds now, so another window's remembered values survive (see
    /// [`merged`]).
    pub(super) fn save_client_state(&self, change: impl FnOnce(&mut ClientState) + Send + 'static) {
        let store = Arc::clone(&self.client_state_store);
        let newer = Arc::clone(&self.client_state_newer);
        let spawned = thread::Builder::new()
            .name("jetty-save-state".into())
            .spawn(move || {
                // A newer file refuses the save too (logged once).
                let state = merged(store.load(), change);
                save_logged(&*store, &newer, state);
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not save the client state");
        }
    }
}

#[cfg(test)]
mod tests {
    use jetty_core::{OverviewGrouping, OverviewLayout};

    use super::*;

    #[test]
    fn a_save_changes_only_its_own_value() {
        // Another window saved a height; this one changes the grouping.
        let stored = ClientState::default().with_scratch_height(0.6);
        let saved = merged(Ok(stored), |s| {
            s.overview.group = OverviewGrouping::Workspace;
        });
        assert!((saved.scratch_height - 0.6).abs() < f32::EPSILON);
        assert_eq!(saved.overview.group, OverviewGrouping::Workspace);
        // An unreadable file: the change on the defaults.
        let saved = merged(Err(StoreError::Corrupt("x".into())), |s| {
            *s = s.with_scratch_height(0.5);
        });
        assert!((saved.scratch_height - 0.5).abs() < f32::EPSILON);
        assert_eq!(saved.overview, OverviewLayout::default());
    }
}
