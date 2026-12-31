//! Connections without a workspace (an empty window showing only the
//! Overview, and the tray helper), the Overview subscription, previews, and
//! focus.
//!
//! The Overview is built once per router iteration, when something it shows
//! may have changed (`Overview::mark_stale`) and someone receives it:
//! windows that subscribed, and every empty window and tray helper (they are
//! always subscribed). A view equal to the last one published is sent only
//! to subscribers that just asked for it (see
//! `Connections::publish_overview`).
//!
//! A preview streams a terminal to a connection that does not show it: a
//! window with its Overview open, or an empty window. The terminal then counts
//! as visible, and the connection may type into it and resize it (the last
//! resize received wins, `crate::term_op`), but never scrolls or clicks it:
//! those stay with the window showing it. A window may also preview a
//! terminal of its own workspace; one it shows is not streamed again. While a
//! window's Overview is open, its panes count as hidden and only its preview
//! as shown (#128).
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use witty_core::{TerminalId, WindowId, WorkspaceId};
use witty_protocol::{AttachTo, ClientMsg, LaunchSpec, OverviewRequest, ServerMsg};

use super::Router;
use super::connections::{Connection, Role};
use super::launch::{model_launch, path_of};
use super::overview_actions::is_row_action;
use super::view_pace::ViewCause;
use crate::client::ClientLink;
use witty_protocol::convert::session_views;

impl Router {
    /// A connection without a workspace attached: no model change. It gets
    /// the Recently closed list, a first Overview at the end of this router
    /// iteration, and (an empty window) the notice held for it, then, if its link
    /// asks (`ClientLink::show_overview`), `OverviewRequest::Show`; it is
    /// subscribed from now on. It counts as a client for the server's start;
    /// an empty window, never the tray, keeps a server without terminals
    /// alive while it is open (ADR-0035, `Router::keeping_alive`). The helper
    /// tells a tray (`Helper::tray_attached`) by the launch token it sent: the
    /// server's own launch's, or hand-started; it launches none while a
    /// hand-started one is attached. The connection's role keeps the answer.
    pub(super) fn attach_observer(&mut self, link: ClientLink) {
        let w = link.window;
        let kind = if let AttachTo::Tray { launch_token } = &link.attach {
            Some(self.helper.tray_attached(launch_token.as_ref()))
        } else {
            None
        };
        let tray = kind.is_some();
        let show_overview = link.show_overview && !tray;
        let role = kind.map_or(Role::EmptyWindow, Role::Tray);
        self.connections.insert(w, Connection::new(link, role));
        self.connections.give_installed(w);
        tracing::info!(window = w.get(), ?kind, "observer attached");
        let closed = session_views(self.model.recently_closed());
        self.connections.send(w, ServerMsg::ClosedSessions(closed));
        self.want_fresh_overview(w);
        if !tray {
            self.connections.give_attach_notice(w, None);
            self.connections.give_witty_mode(w);
        }
        if show_overview {
            self.connections
                .send(w, ServerMsg::OverviewRequest(OverviewRequest::Show));
        }
    }

    /// A command from observer `w`. Both roles may subscribe, report focus,
    /// leave, reveal a terminal, raise a workspace's window, set attention,
    /// ask for the Overview and reopen a closed session; the tray reports
    /// desktop services; an empty window also previews and types into
    /// terminals, resizes the one it previews, takes row actions, chooses a
    /// workspace and may quit everything. The rest is ignored: it has no
    /// workspace.
    #[allow(clippy::too_many_lines)] // one arm per message: the match names every variant
    pub(super) fn observer_command(&mut self, w: WindowId, msg: ClientMsg) {
        let Some(tray) = self.connections.get(w).map(Connection::tray_kind) else {
            return;
        };
        match msg {
            // Always subscribed: `on` asks for a fresh view, `off` is ignored.
            ClientMsg::SubscribeOverview { on: true } => self.want_fresh_overview(w),
            ClientMsg::WindowFocused { focused } => self.window_focused(w, focused),
            ClientMsg::Detach => {
                if let Some(kind) = tray {
                    self.helper.said_goodbye(kind);
                }
                self.let_go(w, true);
            }
            ClientMsg::Reveal {
                term,
                activation_token,
            } => self.reveal(w, term.into(), activation_token),
            ClientMsg::RaiseWorkspace {
                workspace,
                activation_token,
            } => self.raise_workspace(w, workspace.into(), activation_token),
            ClientMsg::SetAttention { term, attention } => {
                self.set_attention(term.into(), attention);
            }
            ClientMsg::ShowOverview {
                activation_token,
                request,
            } => self.show_overview(w, activation_token, request),
            ClientMsg::ReopenClosed {
                session,
                rerun,
                launch,
            } => self.reopen_detached(w, session.into(), rerun, launch.as_ref().map(model_launch)),
            ClientMsg::DesktopServices {
                tray_host,
                notification_service,
                hint,
            } if tray.is_some() => self.desktop_services(tray_host, notification_service, hint),
            ClientMsg::Sync { id } => self.sync(w, id),
            // The rest are an empty window's; from the tray they are ignored. Queries (`Span`, `Search`, `LinkAt`,
            // …) name a workspace's terminal: neither this nor `empty_window_command` answers them.
            msg @ (ClientMsg::SubscribeOverview { on: false }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::Hello { .. }
            | ClientMsg::Pace { .. }
            | ClientMsg::FrameDone { .. }
            | ClientMsg::Paste { .. }
            | ClientMsg::PasteRaw { .. }
            | ClientMsg::DropPaths { .. }
            | ClientMsg::Resize { .. }
            | ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Mouse { .. }
            | ClientMsg::NewTab { .. }
            | ClientMsg::Split { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::OpenGit { .. }
            | ClientMsg::GitPage { .. }
            | ClientMsg::CreateWorkspaceIn { .. }
            | ClientMsg::MoveWorkspace { .. }
            | ClientMsg::GitAction { .. }
            | ClientMsg::GitRead { .. }
            | ClientMsg::Hosting { .. }
            | ClientMsg::DesktopTheme { .. }
            | ClientMsg::ClipboardAnswer { .. }
            | ClientMsg::SelectTab { .. }
            | ClientMsg::MoveTab { .. }
            | ClientMsg::RenameTab { .. }
            | ClientMsg::QuitAll
            | ClientMsg::Broadcast { .. }
            | ClientMsg::OpenLayout { .. }
            | ClientMsg::ArrangePane { .. }
            | ClientMsg::SwapPanes { .. }
            | ClientMsg::SetRatio { .. }
            | ClientMsg::Attach { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::ClaimDroppedTab { .. }
            | ClientMsg::ToggleScratch
            | ClientMsg::PromoteScratch
            | ClientMsg::Launch { .. }
            | ClientMsg::SetPrefs(_)
            | ClientMsg::RescanInstalled
            | ClientMsg::SetWittyMode { .. }
            | ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::RenameWorkspace { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::MarkSeen { .. }
            | ClientMsg::ActivityOutput { .. }
            | ClientMsg::Consent { .. }
            | ClientMsg::Preview { .. }
            | ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::FocusReport { .. }
            | ClientMsg::SelectRange { .. }
            | ClientMsg::Span { .. }
            | ClientMsg::Search { .. }
            | ClientMsg::SearchVisible { .. }
            | ClientMsg::ScrollTo { .. }
            | ClientMsg::ScrollToOffset { .. }
            | ClientMsg::ScrollToTop { .. }
            | ClientMsg::MarkAllSeen
            | ClientMsg::PromotePane { .. }
            | ClientMsg::EndWorkspace { .. }
            | ClientMsg::AnswerHeld { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. }
            | ClientMsg::QuickSelect { .. }
            | ClientMsg::SubscribeMessages { .. }
            | ClientMsg::SetPairStopped { .. }
            | ClientMsg::DiscardMessage { .. }
            | ClientMsg::SetTerminalMessages { .. }
            | ClientMsg::SetAgentMessages { .. }
            | ClientMsg::LinkAt { .. }) => {
                if tray.is_none() {
                    self.empty_window_command(w, msg);
                }
            }
        }
    }

    /// A tray request can use an empty window for confirmation.
    fn quit_from_empty_window(&mut self, w: WindowId) {
        tracing::info!(window = w.get(), "quit all requested from an empty window");
        let fx = self.quit_all_clearing();
        self.apply(fx);
    }

    /// What only an empty window may do.
    #[allow(clippy::too_many_lines)] // one arm per message: the match names every variant
    fn empty_window_command(&mut self, w: WindowId, msg: ClientMsg) {
        match msg {
            ClientMsg::CreateWorkspaceIn {
                directory,
                name,
                launch,
            } => {
                self.create_workspace_in(w, directory, name.as_deref(), launch.as_ref());
            }
            ClientMsg::Preview { term } => self.set_preview(w, term.map(Into::into)),
            // `Default` is ignored, as from a window (the wire's contract).
            ClientMsg::SwitchWorkspace { to, launch } if !matches!(to, AttachTo::Default) => {
                self.attach_empty_window(w, &to, launch.as_ref());
            }
            ClientMsg::EndWorkspace { workspace } => self.end_workspace(w, workspace.into()),
            ClientMsg::RescanInstalled => self.rescan_installed(),
            ClientMsg::SetWittyMode { on } => self.connections.publish_witty_mode(on),
            ClientMsg::SetPrefs(p) => {
                if let Some(c) = self.connections.get_mut(w) {
                    c.set_prefs(p);
                }
            }
            ClientMsg::QuitAll => self.quit_from_empty_window(w),
            // Limited to its preview there, except Clear all and what is about messages between agents.
            msg @ (ClientMsg::Paste { .. }
            | ClientMsg::PasteRaw { .. }
            | ClientMsg::DropPaths { .. }
            | ClientMsg::Key { .. }
            | ClientMsg::Text { .. }
            | ClientMsg::FocusReport { .. }
            | ClientMsg::MarkSeen { .. }
            | ClientMsg::MarkAllSeen
            | ClientMsg::SubscribeMessages { .. }
            | ClientMsg::SetPairStopped { .. }
            | ClientMsg::DiscardMessage { .. }
            | ClientMsg::SetTerminalMessages { .. }
            | ClientMsg::SetAgentMessages { .. }
            | ClientMsg::Resize { .. }) => {
                self.terminal_command(w, msg);
            }
            // A row action applies wherever its tab or terminal is; the rest are ignored: it has no workspace (a
            // `Default` switch is ignored, as from a window).
            msg @ (ClientMsg::Hello { .. }
            | ClientMsg::Pace { .. }
            | ClientMsg::FrameDone { .. }
            | ClientMsg::Scroll { .. }
            | ClientMsg::ScrollToBottom { .. }
            | ClientMsg::Mouse { .. }
            | ClientMsg::NewTab { .. }
            | ClientMsg::Split { .. }
            | ClientMsg::CloseTerminal { .. }
            | ClientMsg::CloseTab { .. }
            | ClientMsg::CloseUnlessRunning(_)
            | ClientMsg::Focus { .. }
            | ClientMsg::OpenGit { .. }
            | ClientMsg::GitPage { .. }
            | ClientMsg::MoveWorkspace { .. }
            | ClientMsg::GitAction { .. }
            | ClientMsg::GitRead { .. }
            | ClientMsg::Hosting { .. }
            | ClientMsg::DesktopTheme { .. }
            | ClientMsg::ClipboardAnswer { .. }
            | ClientMsg::SelectTab { .. }
            | ClientMsg::MoveTab { .. }
            | ClientMsg::RenameTab { .. }
            | ClientMsg::ReopenClosed { .. }
            | ClientMsg::Detach
            | ClientMsg::Broadcast { .. }
            | ClientMsg::OpenLayout { .. }
            | ClientMsg::ArrangePane { .. }
            | ClientMsg::SwapPanes { .. }
            | ClientMsg::SetRatio { .. }
            | ClientMsg::Attach { .. }
            | ClientMsg::MoveTabToNewWindow { .. }
            | ClientMsg::DropTabOutside { .. }
            | ClientMsg::ClaimDroppedTab { .. }
            | ClientMsg::ToggleScratch
            | ClientMsg::PromoteScratch
            | ClientMsg::Launch { .. }
            | ClientMsg::SwitchWorkspace { .. }
            | ClientMsg::RenameWorkspace { .. }
            | ClientMsg::MoveTabToWorkspace { .. }
            | ClientMsg::MoveTerminalToWorkspace { .. }
            | ClientMsg::ActivityOutput { .. }
            | ClientMsg::Consent { .. }
            | ClientMsg::SubscribeOverview { .. }
            | ClientMsg::Reveal { .. }
            | ClientMsg::SetAttention { .. }
            | ClientMsg::WindowFocused { .. }
            | ClientMsg::ShowOverview { .. }
            | ClientMsg::DesktopServices { .. }
            | ClientMsg::SelectRange { .. }
            | ClientMsg::Span { .. }
            | ClientMsg::Search { .. }
            | ClientMsg::SearchVisible { .. }
            | ClientMsg::ScrollTo { .. }
            | ClientMsg::ScrollToOffset { .. }
            | ClientMsg::ScrollToTop { .. }
            | ClientMsg::PromotePane { .. }
            | ClientMsg::RaiseWorkspace { .. }
            | ClientMsg::AnswerHeld { .. }
            | ClientMsg::MoveTerminalToNewWindow { .. }
            | ClientMsg::QuickSelect { .. }
            | ClientMsg::LinkAt { .. }
            | ClientMsg::Sync { .. }) => {
                if is_row_action(&msg) {
                    self.row_action(w, msg);
                }
            }
        }
    }

    /// Empty window `w` chose a workspace (`SwitchWorkspace`): a
    /// detached one, or a new one with one tab running `launch` (its folder
    /// as for `Attach`); or, for a plain launch's handoff (`Default`), the
    /// most recently detached one, else a new one. It then becomes a window
    /// (same id, same connection, its prefs, preview and focus kept) and gets its workspace view. A workspace
    /// shown in another window, or gone, is refused with a notice and `w`
    /// stays empty.
    pub(super) fn attach_empty_window(
        &mut self,
        w: WindowId,
        to: &AttachTo,
        launch: Option<&LaunchSpec>,
    ) {
        if !self
            .connections
            .get(w)
            .is_some_and(|c| matches!(c.role, Role::EmptyWindow))
        {
            return;
        }
        let mut notice = None;
        let attached = match to {
            AttachTo::Workspace(id) => {
                let ws = WorkspaceId::from(*id);
                let Some(fx) = self.model.attach_window_to(w, ws) else {
                    let text = self.model.workspace(ws).map_or_else(
                        || "That workspace is closed.".to_owned(),
                        |wk| format!("{} is open in another window.", wk.name),
                    );
                    self.connections.send(w, ServerMsg::notice(text));
                    return;
                };
                Some((ws, fx))
            }
            AttachTo::NewWorkspace { cwd_from, name } => {
                let cwd = self.new_workspace_cwd(launch, *cwd_from);
                let launch = launch.map_or_default(model_launch);
                self.new_named_workspace(name.as_deref(), |m| {
                    m.attach_window_to_new(w, cwd, launch)
                })
            }
            AttachTo::Default => self
                .attach_default(
                    w,
                    launch.and_then(path_of),
                    launch.map_or_default(model_launch),
                )
                .map(|(ws, fx, said)| {
                    notice = said;
                    (ws, fx)
                }),
            // Not a workspace to show.
            AttachTo::Profiles
            | AttachTo::Overview
            | AttachTo::Tray { .. }
            | AttachTo::Handoff { .. } => return,
        };
        // `w` is an empty window (an observer), so the model shows nothing in it and never refuses here.
        let Some((ws, fx)) = attached else {
            tracing::warn!(
                window = w.get(),
                "the model refused to show a workspace in an empty window"
            );
            return;
        };
        if !self.connections.take_workspace(w, ws) {
            return;
        }
        tracing::info!(
            window = w.get(),
            workspace = ws.get(),
            "empty window shows a workspace"
        );
        // Its sets are as they were: an empty window streams its preview,
        // which alone counts as shown while its Overview is open.
        let unchanged = self.connections.sync_visibility(w);
        debug_assert!(!unchanged.restreams() && unchanged.old.shown == unchanged.new.shown);
        self.window_attached(w, ws, fx, notice);
    }

    /// Window `w` starts or stops receiving the Overview; starting sends a
    /// fresh view, stopping ends its preview. Its panes count as hidden
    /// while it receives it, and as shown again once it stops.
    pub(super) fn subscribe_overview(&mut self, w: WindowId, on: bool) {
        if self.connections.shows(w).is_none() {
            return;
        }
        self.connections.set_subscribed(w, on);
        if on {
            // Only what counts as shown changes: its session streams the same.
            let change = self.connections.sync_visibility(w);
            let changed = self.publish_shown(w, &change);
            self.stream(w, &change);
            self.want_fresh_overview(w);
            self.status_changed(&changed, ViewCause::Immediate);
        } else {
            // Publishes its panes as shown, with the preview gone.
            self.set_preview(w, None);
        }
    }

    /// Connection `w` previews `term` (or nothing): a subscribed window or an
    /// empty window. Its session streams the terminal (a full update, then
    /// damage) unless its window shows it already, and the terminal counts
    /// as visible. An unknown or exited terminal clears the preview.
    pub(super) fn set_preview(&mut self, w: WindowId, term: Option<TerminalId>) {
        let term = term.filter(|t| self.terminals.contains(*t));
        let Some(c) = self.connections.get(w) else {
            return;
        };
        let old = c.preview();
        let takes = match &c.role {
            Role::Window(s) => s.subscribed() || term.is_none(),
            Role::EmptyWindow => old != term,
            Role::Tray(_) => false,
        };
        if !takes {
            return;
        }
        self.connections.set_preview(w, term);
        let change = self.connections.sync_visibility(w);
        let changed = self.publish_shown(w, &change);
        self.stream(w, &change);
        // Whether someone looks at it may have changed.
        self.overview.mark_stale();
        self.status_changed(&changed, ViewCause::Immediate);
    }

    /// Terminal `t` ended: no connection previews it any more.
    pub(super) fn forget_previews(&mut self, t: TerminalId) {
        let previewing: Vec<WindowId> = self
            .connections
            .iter()
            .filter(|(_, c)| c.preview() == Some(t))
            .map(|(w, _)| w)
            .collect();
        for w in previewing {
            self.set_preview(w, None);
        }
    }

    /// Window `w` (with or without a workspace) gained or lost focus.
    pub(super) fn window_focused(&mut self, w: WindowId, focused: bool) {
        let now = self.now.at;
        let Some(c) = self.connections.get_mut(w) else {
            return;
        };
        c.focus.focused = focused;
        if focused {
            c.focus.at = Some(now);
        }
        self.overview.mark_stale();
    }
}
