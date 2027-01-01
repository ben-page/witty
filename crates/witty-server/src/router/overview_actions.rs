//! What the Overview (in a window, an empty window or the tray) asks of the
//! router: revealing a terminal and raising the window that shows it,
//! raising a workspace's window without changing it, opening the Overview in
//! a window, attention, row actions resolved by id rather than by the
//! requester's workspace, reopening a closed session, what the tray
//! helper found on the desktop, and publishing the Overview.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use witty_core::{Attention, Launch, SessionId, TerminalId, WindowId, WorkspaceId};
use witty_protocol::{
    AttentionView, ClientMsg, DesktopServicesView, MAX_DESKTOP_HINT, OverviewRequest, OverviewView,
    PlacedView, ServerMsg, WireName, WireText, WireToken,
};

use super::Router;
use crate::overview_view::overview_view;
use crate::view::ViewInputs;

/// Whether `msg` is a row action: it names its tab or terminal by id, so it
/// applies wherever that tab or terminal is ([`Router::row_action`]). It names every
/// variant, so a new one is classified here.
pub(super) fn is_row_action(msg: &ClientMsg) -> bool {
    match msg {
        ClientMsg::RenameTab { .. }
        | ClientMsg::CloseTab { .. }
        | ClientMsg::CloseTerminal { .. }
        | ClientMsg::CloseUnlessRunning(_)
        | ClientMsg::MoveTabToNewWindow { .. }
        | ClientMsg::MoveTabToWorkspace { .. }
        | ClientMsg::MoveTerminalToWorkspace { .. }
        | ClientMsg::MoveTerminalToNewWindow { .. } => true,
        ClientMsg::Sync { .. }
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
        | ClientMsg::ReopenClosed { .. }
        | ClientMsg::QuitAll
        | ClientMsg::Detach
        | ClientMsg::Broadcast { .. }
        | ClientMsg::OpenLayout { .. }
        | ClientMsg::ArrangePane { .. }
        | ClientMsg::SwapPanes { .. }
        | ClientMsg::SetRatio { .. }
        | ClientMsg::Attach { .. }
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
        | ClientMsg::MarkSeen { .. }
        | ClientMsg::ActivityOutput { .. }
        | ClientMsg::Consent { .. }
        | ClientMsg::SubscribeOverview { .. }
        | ClientMsg::Preview { .. }
        | ClientMsg::Reveal { .. }
        | ClientMsg::SetAttention { .. }
        | ClientMsg::WindowFocused { .. }
        | ClientMsg::ShowOverview { .. }
        | ClientMsg::DesktopServices { .. }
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
        | ClientMsg::RaiseWorkspace { .. }
        | ClientMsg::AnswerHeld { .. }
        | ClientMsg::QuickSelect { .. }
        | ClientMsg::SubscribeMessages { .. }
        | ClientMsg::SetPairStopped { .. }
        | ClientMsg::DiscardMessage { .. }
        | ClientMsg::SetTerminalMessages { .. }
        | ClientMsg::SetAgentMessages { .. }
        | ClientMsg::LinkAt { .. } => false,
    }
}

impl Router {
    /// Check before a reveal changes focus or a reopen consumes a session.
    /// The tray may be acting through a single window, an empty window can
    /// always attach, and other windows would have to switch or open another.
    fn refuse_detached_action(&mut self, w: WindowId) -> bool {
        let target = if self.connections.is_tray(w) {
            self.connections.single_window_target(false)
        } else {
            Some(w)
        };
        target.is_some_and(|t| self.connections.shows(t).is_some() && self.refuse_detach(t))
    }

    /// Brings terminal `t` to the front for connection `w`: its tab is
    /// selected and focused (or its scratch shown). Shown in `w`: nothing
    /// more. Shown in another window: that window gets its view, then
    /// `Raise` with `activation_token`. Detached: delivered to `w` as if it
    /// followed it: a window in window mode is told to open one, one
    /// in switcher or single window mode switches to it, an empty window
    /// shows it in place, the tray is told to open a window (when the window
    /// used most recently is in single window mode, that one shows it and is
    /// raised with `activation_token`; see [`deliver`](Self::deliver)).
    pub(super) fn reveal(
        &mut self,
        w: WindowId,
        t: TerminalId,
        activation_token: Option<WireToken>,
    ) {
        if self
            .model
            .workspace_of(t)
            .and_then(|id| self.model.workspace(id))
            .is_some_and(|ws| ws.shown_in.is_none())
            && self.refuse_detached_action(w)
        {
            return;
        }
        let Some((ws, fx)) = self.model.reveal(t) else {
            return;
        };
        // The view goes out (coalesced) before the `Raise` queued below.
        self.apply(fx);
        match self.model.workspace(ws).and_then(|wk| wk.shown_in) {
            Some(shown) if shown == w => {}
            Some(shown) => self
                .connections
                .send(shown, ServerMsg::raise(activation_token)),
            // Detached and followed: `deliver` never says what happened to it.
            None => self.deliver(w, ws, true, PlacedView::Opened, activation_token),
        }
    }

    /// Brings workspace `ws`'s window to the front for connection `w`,
    /// changing nothing in the workspace (its tab, focused pane and scratch
    /// terminal stay). Shown in `w`: nothing. Shown in another window: that
    /// window gets `Raise` with `activation_token`. Detached: delivered to
    /// `w` as [`reveal`](Self::reveal) delivers one. Unknown: nothing.
    pub(super) fn raise_workspace(
        &mut self,
        w: WindowId,
        ws: WorkspaceId,
        activation_token: Option<WireToken>,
    ) {
        let Some(shown_in) = self.model.workspace(ws).map(|wk| wk.shown_in) else {
            return;
        };
        if shown_in.is_none() && self.refuse_detached_action(w) {
            return;
        }
        match shown_in {
            Some(shown) if shown == w => {}
            Some(shown) => self
                .connections
                .send(shown, ServerMsg::raise(activation_token)),
            // Detached and followed: `deliver` never says what happened to it.
            None => self.deliver(w, ws, true, PlacedView::Opened, activation_token),
        }
    }

    /// Opens the Overview for `request`: in the most recently focused
    /// window, raised first with `activation_token`; with no window open,
    /// requester `w` is told to open one for it.
    pub(super) fn show_overview(
        &mut self,
        w: WindowId,
        activation_token: Option<WireToken>,
        request: OverviewRequest,
    ) {
        match self.connections.last_focused_window() {
            Some(target) => {
                self.connections
                    .send(target, ServerMsg::raise(activation_token));
                self.connections
                    .send(target, ServerMsg::OverviewRequest(request));
            }
            None => self
                .connections
                .send(w, ServerMsg::OpenOverview { request }),
        }
    }

    /// Sets how much terminal `t` may interrupt the user.
    pub(super) fn set_attention(&mut self, t: TerminalId, attention: AttentionView) {
        let fx = self.model.set_attention(t, Attention::from(attention));
        self.apply(fx);
    }

    /// A row action ([`is_row_action`]) from connection `w`: the tab or
    /// terminal is looked up by id in whichever workspace holds it. A move
    /// is then delivered to `w` ([`deliver`](Self::deliver)); "Move Tab to
    /// New Window" tells `w` to open the window. An unknown id changes
    /// nothing.
    // Picks out its own variants: callers pass only what `is_row_action` accepts, and that match names every
    // variant.
    #[allow(clippy::wildcard_enum_match_arm)]
    pub(super) fn row_action(&mut self, w: WindowId, msg: ClientMsg) {
        let fx = match msg {
            ClientMsg::RenameTab { tab, title } => {
                let tab = tab.into();
                let Some(ws) = self.model.workspace_of_tab(tab) else {
                    return;
                };
                self.model
                    .rename_tab(ws, tab, title.map(WireName::into_string))
            }
            ClientMsg::CloseTab { tab } => return self.close_tab(tab.into()),
            ClientMsg::CloseTerminal { term } => return self.close_terminal(term.into()),
            ClientMsg::CloseUnlessRunning(target) => return self.close_unless_running(w, target),
            ClientMsg::MoveTabToNewWindow { tab } => {
                self.move_tab_to_new_window(w, tab.into());
                return;
            }
            ClientMsg::MoveTabToWorkspace { tab, to } => {
                self.move_tab(w, tab.into(), &to);
                return;
            }
            ClientMsg::MoveTerminalToWorkspace { term, to } => {
                self.move_terminal(w, term.into(), &to);
                return;
            }
            ClientMsg::MoveTerminalToNewWindow { term } => {
                self.move_terminal_to_new_window(w, term.into());
                return;
            }
            _ => return,
        };
        self.apply(fx);
    }

    /// Reopens closed `session` as the only tab of a new detached workspace
    /// (from the Overview of an empty window or the tray), then delivers it
    /// to `w` as if it followed it: an empty window shows it in place, the
    /// tray is told to open a window (or, when the window used most recently is
    /// in single window mode, that one shows it).
    pub(super) fn reopen_detached(
        &mut self,
        w: WindowId,
        session: SessionId,
        rerun: bool,
        launch: Option<Launch>,
    ) {
        if self.refuse_detached_action(w) {
            return;
        }
        let Some((ws, fx)) =
            self.model
                .reopen_closed_detached(session, rerun, launch, self.now.unix)
        else {
            return;
        };
        self.apply(fx);
        // Detached and followed: `deliver` never says what happened to it.
        self.deliver(w, ws, true, PlacedView::Opened, None);
    }

    /// The tray helper's report: stored for the Overview. A `hint` (already
    /// de-duplicated by the helper) goes as one notice to the most recently
    /// focused window, or is held for the next window that attaches.
    pub(super) fn desktop_services(
        &mut self,
        tray_host: bool,
        notification_service: bool,
        hint: Option<WireText<MAX_DESKTOP_HINT>>,
    ) {
        self.connections.set_desktop(DesktopServicesView {
            checked: true,
            tray_host,
            notification_service,
        });
        self.overview.mark_stale();
        let Some(text) = hint.map(WireText::into_string) else {
            return;
        };
        match self.connections.last_focused_window() {
            Some(w) => self.connections.send(w, ServerMsg::notice(text)),
            None => self.connections.hold_hint(text),
        }
    }

    /// Subscriber `w` gets the Overview at the next publish, even if it did
    /// not change.
    pub(super) fn want_fresh_overview(&mut self, w: WindowId) {
        self.connections.want_fresh_overview(w);
        self.overview.mark_stale();
    }

    /// What views read besides the model.
    pub(super) fn view_inputs(&self) -> ViewInputs<'_> {
        ViewInputs {
            status: self.status.board(),
            messages: &self.messages.views,
        }
    }

    /// The Overview as it stands.
    pub(super) fn overview_now(&self) -> OverviewView {
        let board = self.status.board();
        let inputs = self.view_inputs();
        // Not busy before the first poll, which makes the Overview stale once it has looked.
        let busy = |t| board.sampled_shell_foreground(t).is_some() && self.running(t);
        overview_view(
            &self.model,
            &inputs,
            &|t| self.connections.looking(t),
            &busy,
            self.connections.desktop(),
            self.crash_protection_off,
        )
    }

    /// Once per router iteration: when something the Overview shows may have
    /// changed (at once, or from output within its interval: see `overview`)
    /// and anyone receives it, builds one view and sends it to every
    /// subscriber, unless it equals the last one sent; then only subscribers
    /// that asked for a fresh view get it. With no one receiving it, forgets
    /// what was sent and re-arms the cut warning (`Overview::unwatched`).
    pub(super) fn publish_overview(&mut self) {
        if !self.overview.take_stale(self.now.at) {
            return;
        }
        if !self.connections.has_subscribers() {
            self.connections.forget_overview();
            self.overview.unwatched();
            return;
        }
        let view = self.overview_now();
        self.overview.note_overview_cut(view.truncated);
        self.connections.publish_overview(view);
    }
}
