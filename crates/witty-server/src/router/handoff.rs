//! A launch's handoff in single window mode (ADR-0031): running `witty`,
//! `witty --new-workspace` or `witty --attach-workspace` while a window is
//! open attaches with `AttachTo::Handoff`. The window used most recently, if
//! it is in single window mode ([`Router::handoff_target`]), carries out the
//! request and is raised with the launch's activation token; the launch is
//! answered `HandedOff` and its connection closes, so it exits without a
//! window. With no such window, `attach` maps the request to a normal attach
//! instead, whose window counts as in single window mode until it says its
//! mode.

use witty_core::WindowId;
use witty_protocol::{AttachTo, HandoffRequest, ServerMsg, WireToken};

use super::Router;
use crate::client::ClientLink;

impl Router {
    /// The window that carries out a launch's `request`: the one that shows
    /// the workspace it asks for, whatever its mode (it is only raised), else
    /// the one the launch may switch (`Connections::single_window_target`).
    pub(super) fn handoff_target(&self, request: HandoffRequest) -> Option<WindowId> {
        let needs_switch = match request {
            HandoffRequest::Raise => false,
            HandoffRequest::NewWorkspace { .. } => true,
            HandoffRequest::Workspace(id) => match self.model.workspace(id.into()) {
                Some(ws) if ws.shown_in.is_some() => return ws.shown_in,
                Some(_) => true,
                None => false, // An unknown workspace only raises the last window.
            },
        };
        // After an abort, let the launch attach for itself if this window
        // would refuse the switch. HandedOff would lose the launch.
        self.connections
            .single_window_target(true)
            .filter(|&w| !needs_switch || !self.connections.must_stay_visible(w))
    }

    /// Carries out launch `link`'s `request` in window `target`, then raises
    /// it with `activation_token` and answers the launch `HandedOff`:
    /// - `Raise` only raises, except that an empty window first gets a
    ///   workspace as a default attach would (the most recently detached
    ///   one, else a new one whose tab runs the launch's profile);
    /// - `NewWorkspace` switches `target` to a new workspace whose tab runs
    ///   the launch's profile (an empty window attaches it);
    /// - `Workspace` switches `target` to that workspace when it is detached;
    ///   one `target` shows already, or an unknown one, changes nothing but
    ///   the raise.
    pub(super) fn hand_off(
        &mut self,
        target: WindowId,
        request: HandoffRequest,
        activation_token: Option<WireToken>,
        link: ClientLink,
    ) {
        match request {
            HandoffRequest::NewWorkspace { cwd_from } => {
                let to = AttachTo::NewWorkspace {
                    cwd_from,
                    name: None,
                };
                self.show_here(target, &to, link.launch.as_deref());
            }
            HandoffRequest::Workspace(id) => {
                self.show_here(target, &AttachTo::Workspace(id), None);
            }
            // A plain launch leaves the user a terminal: an empty window
            // attaches as `AttachTo::Default` would.
            HandoffRequest::Raise if self.connections.shows(target).is_none() => {
                self.attach_empty_window(target, &AttachTo::Default, link.launch.as_deref());
            }
            // Only the raise.
            HandoffRequest::Raise => {}
        }
        // The view goes out (coalesced) before the `Raise` queued here.
        self.connections
            .send(target, ServerMsg::raise(activation_token));
        tracing::info!(
            window = target.get(),
            launch = link.window.get(),
            ?request,
            "launch handed off"
        );
        self.connections
            .close(link.window, link, ServerMsg::HandedOff);
    }
}
