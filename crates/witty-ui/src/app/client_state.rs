//! Saving the client state (`client-state.json`: the scratch terminal's
//! height, Overview layout, Witty mode, tree order and sidebar widths) off the UI thread. Every
//! window process shares the file, so a save applies its one change to what
//! the file holds then, never this window's whole copy: another window's
//! change survives.
//!
//! Witty mode is app-wide, so it has two stores: the server's memory while
//! it runs (it sends `WittyMode` to every window on each change and to each
//! window that attaches) and this file across restarts, which a window reads
//! only to start with a value before the server answers. The toggle saves
//! nothing; each window saves the server's answer, so the file ends on the
//! server's last value even when two windows toggle at once.

use std::sync::Arc;
use std::thread;

use witty_core::{ClientState, OverviewLayout, StoreError};
use witty_protocol::ClientMsg;

use super::ClientApp;
use super::scratch::save_logged;

/// Applies `change` to the `stored` state, using the default when it could not be read.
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
        self.client_state.set_scratch_height(fraction);
    }

    /// Apply the tree order to other Git tabs and remember it across launches.
    pub(super) fn keep_tree_sort(&mut self, sort: witty_core::git::explore::TreeSort) {
        if sort != self.client_state.tree_sort {
            self.client_state.tree_sort = sort;
            self.save_client_state(move |s| s.tree_sort = sort);
        }
    }

    /// Keeps `layout` as the Overview's and saves it, when it differs from
    /// the layout kept.
    pub(super) fn keep_overview_layout(&mut self, layout: OverviewLayout) {
        if layout != self.client_state.overview {
            self.client_state.overview = layout;
            self.save_client_state(move |s| s.overview = layout);
        }
    }

    /// Flips Witty mode for the whole app: shows it at once and tells the
    /// server, which sends it to every window, this one included. The save
    /// waits for that answer ([`Self::server_witty_mode`]).
    pub(super) fn toggle_witty_mode(&mut self) {
        let on = !self.witty_mode;
        self.set_witty_mode(on);
        self.send(ClientMsg::SetWittyMode { on });
    }

    /// Applies Witty mode `on` as the server sent it, and keeps it for the
    /// next window's start (saved off the render thread) when it differs
    /// from the value this window last saved, or loaded: every window
    /// converges the file on the server's last value.
    pub(super) fn server_witty_mode(&mut self, on: bool) {
        self.set_witty_mode(on);
        if on != self.client_state.witty_mode {
            self.client_state.witty_mode = on;
            self.save_client_state(move |s| s.witty_mode = on);
        }
    }

    /// Saves the client state on a short-lived thread (the UI never touches
    /// the filesystem or waits on it): `change` applied to what the file
    /// holds now, so another window's remembered values survive (see
    /// [`merged`]).
    pub(super) fn save_client_state(&self, change: impl FnOnce(&mut ClientState) + Send + 'static) {
        let store = Arc::clone(&self.client_state_store);
        let newer = Arc::clone(&self.client_state_newer);
        let spawned = thread::Builder::new()
            .name("witty-save-state".into())
            .spawn(move || {
                let state = merged(store.load(), change);
                save_logged(&*store, &newer, &state);
            });
        if let Err(e) = spawned {
            tracing::warn!(error = %e, "could not save the client state");
        }
    }
}

#[cfg(test)]
mod tests {
    use witty_core::{OverviewGrouping, OverviewLayout};
    use witty_protocol::ServerMsg;

    use super::*;

    #[test]
    fn a_witty_mode_from_the_server_that_differs_is_saved_once() {
        let mut app = ClientApp::for_test();
        let saved = app.saves_to_channel();
        app.settle();
        app.deliver(ServerMsg::WittyMode { on: false });
        app.deliver(ServerMsg::WittyMode { on: false });
        let states: Vec<bool> = app
            .saved_states(&saved)
            .iter()
            .map(|s| s.witty_mode)
            .collect();
        assert_eq!(states, [false]);
        assert!(!app.witty_mode);
    }

    #[test]
    fn a_witty_mode_from_the_server_equal_to_the_saved_one_is_not_saved() {
        let mut app = ClientApp::for_test();
        let saved = app.saves_to_channel();
        app.settle();
        assert!(app.client_state.witty_mode, "the loaded value");
        app.deliver(ServerMsg::WittyMode { on: true });
        assert_eq!(app.saved_states(&saved), []);
        assert!(app.witty_mode);
    }

    #[test]
    fn a_save_changes_only_its_own_value() {
        // Another window saved a height; this one changes the grouping.
        let stored = ClientState::default().with_scratch_height(0.6);
        let saved = merged(Ok(stored), |s| {
            s.overview.group = OverviewGrouping::Workspace;
        });
        assert!((saved.scratch_height() - 0.6).abs() < f32::EPSILON);
        assert_eq!(saved.overview.group, OverviewGrouping::Workspace);
        // An unreadable file: the change on the defaults.
        let saved = merged(Err(StoreError::Corrupt("x".into())), |s| {
            s.set_scratch_height(0.5);
        });
        assert!((saved.scratch_height() - 0.5).abs() < f32::EPSILON);
        assert_eq!(saved.overview, OverviewLayout::default());
    }
}
