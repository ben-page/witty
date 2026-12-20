//! Windows coming and going: an attach as it asks (or held by an upgrade, a handoff or the wait for the relaunched
//! windows), a window's welcome, and its detach, removal or close, with the turn's detach point for overflowed
//! connections.

use witty_core::{Effect, WindowId, WorkspaceId};
use witty_protocol::convert::session_views;
use witty_protocol::{AttachTo, ServerMsg};

use super::Router;
use super::connections::{Connection, Role, Shows};
use super::launch::{model_launch, path_of};
use super::view_pace::ViewCause;
use crate::client::ClientLink;

impl Router {
    pub(super) fn attach(&mut self, link: ClientLink) {
        // A lookup opens no window, participates in no handoff and never changes the session bus.
        if link.attach == AttachTo::Profiles {
            self.attach_as_asked(link);
            return;
        }
        // A window that comes while an upgrade runs is answered once it ends (see `takeover`).
        let Some(link) = self.takeover.hold_attach(link) else {
            return;
        };
        // Every window says which session bus it lives on, whether or not a window carries its request out.
        if !matches!(link.attach, AttachTo::Tray { .. }) {
            self.helper
                .session_bus_seen(self.now.at, link.session_bus.as_deref());
        }
        self.hand_off_or_attach(link);
    }

    /// A window that waited for the relaunched windows attaches, unless an upgrade under way holds it again.
    pub(super) fn attach_released(&mut self, link: ClientLink) {
        if let Some(link) = self.takeover.hold_attach(link) {
            self.hand_off_or_attach(link);
        }
    }

    /// A launch in single window mode: a window carries its request out ([`handoff_target`](Self::handoff_target)), or
    /// with none to do so it attaches as asked, as every other attach does. After an upgrade, a plain attach waits for
    /// the relaunched windows first (see `reattach`).
    fn hand_off_or_attach(&mut self, link: ClientLink) {
        if let AttachTo::Handoff {
            request,
            activation_token,
        } = &link.attach
            && let Some(target) = self.handoff_target(*request)
        {
            let (request, token) = (*request, activation_token.clone());
            self.hand_off(target, request, token, link);
            return;
        }
        let Some(mut link) = self.hold_for_reattach(link) else {
            return;
        };
        if let AttachTo::Handoff { request, .. } = link.attach {
            link.attach_instead(request.attach_to());
        }
        self.attach_as_asked(link);
    }

    /// Attaches `link` as its `attach` asks, a handoff already resolved: to a workspace, a new one, the Overview or
    /// the tray, or as `AttachTo::Default` does.
    pub(super) fn attach_as_asked(&mut self, link: ClientLink) {
        let w = link.window;
        let launch = link.launch.as_deref().map_or_default(model_launch);
        let launch_path = link.launch.as_deref().and_then(path_of);
        let mut notice = None;
        let attached = match &link.attach {
            AttachTo::Profiles => {
                return self
                    .connections
                    .lookup_profiles(link, self.scanner.is_some());
            }
            AttachTo::Workspace(id) => {
                let id = WorkspaceId::from(id.0);
                self.model.attach_window_to(w, id).map(|fx| (id, fx))
            }
            AttachTo::NewWorkspace { cwd_from, name } => {
                let cwd = self.new_workspace_cwd(link.launch.as_deref(), *cwd_from);
                self.new_named_workspace(name.as_deref(), |m| {
                    m.attach_window_to_new(w, cwd, launch)
                })
            }
            AttachTo::Overview | AttachTo::Tray { .. } => {
                self.attach_observer(link);
                return;
            }
            // A handoff with no window to carry it out was turned into the attach it asks for above.
            AttachTo::Default | AttachTo::Handoff { .. } => self
                .attach_default(w, launch_path, launch)
                .map(|(ws, fx, said)| {
                    notice = said;
                    (ws, fx)
                }),
        };
        // A new connection's window id is fresh, so only a workspace shown elsewhere or gone is refused here.
        let Some((ws, fx)) = attached else {
            tracing::info!(window = w.get(), attach = ?link.attach, "attach refused");
            self.connections.refuse(w, link);
            return;
        };
        self.register_client(w, link, ws, fx, notice);
    }

    /// Registers window `w`, which the model shows `ws` in, and welcomes it
    /// ([`window_attached`](Self::window_attached)).
    pub(super) fn register_client(
        &mut self,
        w: WindowId,
        link: ClientLink,
        ws: WorkspaceId,
        fx: Vec<Effect>,
        notice: Option<String>,
    ) {
        let role = Role::Window(Shows::new(ws, false));
        self.connections.insert(w, Connection::new(link, role));
        self.window_attached(w, ws, fx, notice);
        self.connections.give_installed(w);
    }

    /// Window `w` now shows `ws` (it attached, or an empty window chose it):
    /// applies `fx` and gives it what a window gets on attach: the workspace
    /// list, Recently closed, busy flags, and `notice` with what is held for it,
    /// what starting its terminal has to say included
    /// (`Connections::give_attach_notice`). A start that fails may close it: see
    /// [`workspace_ended`](Self::workspace_ended).
    pub(super) fn window_attached(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        fx: Vec<Effect>,
        notice: Option<String>,
    ) {
        tracing::info!(window = w.get(), workspace = ws.get(), "client attached");
        self.helper.window_attached(self.now.at);
        self.connections.begin_attach(w);
        self.apply(fx);
        self.give_workspaces(w);
        self.give_needs_you(w);
        let closed = session_views(self.model.recently_closed());
        self.connections.send(w, ServerMsg::ClosedSessions(closed));
        self.poll_busy(w);
        self.connections.give_attach_notice(w, notice);
        self.connections.give_witty_mode(w);
    }

    /// The client left (`Detach` or connection end), or the router lets it
    /// go after its queue refused a message: its workspace stays. An empty
    /// window or the tray is just forgotten.
    pub(super) fn detach(&mut self, w: WindowId) {
        // What it sent during an upgrade goes with it (see `takeover`), and an attach that waited (`reattach`).
        self.takeover.forget_window(w);
        self.forget_reattach_window(w);
        self.connections.forget_profile_lookup(w);
        self.let_go(w, false);
    }

    /// Lets connection `w` go, marked overflowed or not; `goodbye` when it
    /// said `Detach` first. Each consent request it left open is held again
    /// (see `consent_window_gone`).
    pub(super) fn let_go(&mut self, w: WindowId, goodbye: bool) {
        let Some(c) = self.connections.any(w) else {
            return;
        };
        let Some(terms) = c.shows().map(|s| s.terms.clone()) else {
            if let Some(c) = self.remove_connection(w) {
                self.forget_connection(w, &c);
                c.link.hangup.shutdown();
                // A focused empty window may have been looking at its preview.
                self.overview.mark_stale();
                tracing::info!(window = w.get(), goodbye, "observer removed");
            }
            self.consent_window_gone(w);
            return;
        };
        self.cancel_drop_from(w);
        // The terminals go out of view, where their folders are looked at less often: note them now.
        self.observe_cwds(&terms);
        if self.remove_client(w) {
            self.model.detach_window(w, self.now.unix);
            // The workspace is detached now: other windows' lists and the Overview show it so.
            self.overview.mark_stale();
            self.publish_workspaces();
        }
        self.consent_window_gone(w);
    }

    /// Forgets connection `w`, marked overflowed or not, and tells the helper when it was a tray, and which. Every
    /// removal of a connection that may be a tray goes through here, so each hand-started tray is counted out once.
    /// It asks no window a consent request `w` left open: the server's end (after a panic too) and an upgrade's
    /// handoff remove every connection through here, each window about to be closed or handed over, and the panic
    /// path runs no bookkeeping before `WindowClosed`. A window lost while the server runs asks through
    /// [`let_go`](Self::let_go), one closed on purpose through [`close_window`](Self::close_window).
    pub(super) fn remove_connection(&mut self, w: WindowId) -> Option<Connection> {
        let c = self.connections.remove(w)?;
        if let Some(kind) = c.tray_kind() {
            self.helper.tray_detached(kind);
        }
        Some(c)
    }

    /// Forgets a window, marked overflowed or not, and cuts its connection.
    /// Returns whether it existed.
    pub(super) fn remove_client(&mut self, w: WindowId) -> bool {
        let Some(c) = self.remove_connection(w) else {
            return false;
        };
        self.forget_connection(w, &c);
        // Also unblocks a session thread stuck writing to a client that
        // stopped reading.
        c.link.hangup.shutdown();
        tracing::info!(window = w.get(), "client removed");
        true
    }

    /// Closes a client's window on purpose: tells it so, after everything
    /// already queued for it, and lets its session end the connection. A
    /// consent request it left open is held again.
    pub(super) fn close_window(&mut self, w: WindowId) {
        let Some(c) = self.connections.take_window(w) else {
            return;
        };
        self.forget_connection(w, &c);
        self.connections.close(w, c.link, ServerMsg::WindowClosed);
        self.consent_window_gone(w);
    }

    /// Connection `w`, just forgotten, shows nothing any more: its damage
    /// routing stops, the status board learns what it no longer shows and a
    /// view waiting for its interval is dropped.
    pub(super) fn forget_connection(&mut self, w: WindowId, c: &Connection) {
        if c.upgrade_aborted || self.takeover.is_active() {
            // Never consume a reopened session after its old window closed.
            self.placement.forget_window(w);
            self.takeover.forget_placements(w);
        }
        self.view_pace.forget(w);
        self.terminals.stop_streaming(&c.link.damage, c.streamed());
        let elsewhere = self.connections.shown_elsewhere(w);
        let changed = self
            .status
            .publish_visibility(elsewhere, (c.shown(), &[]), self.now.at);
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// The turn's detach point: lets every connection marked overflowed go,
    /// in the order they were marked, until none is left (letting one go
    /// sends to others, which may mark them).
    pub(super) fn drop_overflowed(&mut self) {
        loop {
            let marked = self.connections.take_overflowed();
            if marked.is_empty() {
                return;
            }
            for w in marked {
                tracing::warn!(
                    window = w.get(),
                    "client's queue refused a message (over budget or session ended); dropping it"
                );
                if let Some(kind) = self.connections.any(w).and_then(Connection::tray_kind) {
                    self.helper.connection_dropped(kind);
                }
                self.detach(w);
            }
        }
    }
}
