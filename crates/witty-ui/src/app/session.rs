//! The server's messages (the connection itself is `connection`): workspace views, screen updates, copied
//! text, Recently closed, busy flags, notices, windows to open, tabs other windows dropped,
//! search answers (for the search bar), the link under the pointer (see
//! `links`), activity, what a close asks (see `close`) and where a tab went (see `toasts`); the Overview's views,
//! requests and preview updates; raises and Overview requests (see `raise`).
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::time::Instant;

use crossbeam_channel::Receiver;
use witty_protocol::{AttachTo, PosRange, ServerMsg, TerminalId, WorkspaceView};
use witty_render::ViewKey;

use super::scratch::selection_survives_scratch;
use super::{ClientApp, Server};
use crate::conn::{Connection, Incoming, UiError};
use crate::consent::OpenDialog;
use crate::mirror::UpdateRoute;
use crate::overview::overlay::OverviewState;
use crate::selection::{CopyTarget, SelectionState};
use crate::toast::{About, Toasts};

impl ClientApp {
    /// Waits on `rx` for the next connection, forgetting the old session's
    /// state.
    pub(super) fn reset(&mut self, rx: Receiver<Result<Connection, UiError>>) {
        self.wait_for_connection(rx);
        // The model, the layout and every per-terminal map, in one: the
        // needs-you count is 0 until the new server says.
        self.stop_broadcast();
        self.removed.extend(self.mirror.reset());
        self.git.reset();
        self.activity_outputs = super::activity::OutputCache::default();
        // The new server sends none until it is asked again.
        self.messages = super::messages::MessagesUi::default();
        self.seqs.clear();
        self.forget_sent_hz();
        // The selection and every request about it, in one: the new server
        // answers none of the old one's requests, and the queued paste goes.
        self.selection = SelectionState::default();
        self.reset_navigation();
        // The new server has none of these presses to release; a separator's
        // ratio was for the old server's tab.
        self.end_every_drag();
        self.drop_scratch_keyboard();
        // A settings dialog puts the window back; no consent answer.
        self.drop_dialog_on_reconnect();
        // The modes tied to the old server's terminals or tabs end (resize
        // mode, the search bar, select mode); menu mode belongs to the
        // window and stays.
        if !self.mode.is_the_windows() {
            self.end_mode();
        }
        // Requests from the old connection: the new server never made them.
        self.consent_queue.clear();
        self.life.reconnect();
        self.links = crate::links::LinkState::default();
        self.reset_windows();
        self.workspaces.reset();
        self.closes.reset();
        // The new server's ids are its own.
        self.toasts = Toasts::default();
        self.raise.reset();
        // Every restart attaches by default: the window gets a workspace.
        self.empty = super::empty_window::EmptyWindow::new(&AttachTo::Default);
        self.forget_overview_on_reconnect();
        self.upgrade.reconnected();
    }

    /// The connect after a reset attaches `attach` after all: a window attaching the Overview has no workspace
    /// until one is chosen there.
    pub(super) fn expect_attach(&mut self, attach: &AttachTo) {
        self.empty = super::empty_window::EmptyWindow::new(attach);
    }

    /// Every drag ends and every press is forgotten, in one (no server will release these presses). What a drag
    /// changed in the window (a panel's width, the scratch height) is saved as its release would save it; a
    /// separator's ratio is not sent.
    pub(super) fn end_every_drag(&mut self) {
        let ended = std::mem::take(&mut self.pointer).end_drags();
        self.finish_drags(crate::pointer::Ended { sep: None, ..ended });
    }

    /// Takes what arrived and applies it (from `logic`, so also while the
    /// window is hidden): the messages, then the connection's end, which
    /// arrives after every message before it.
    pub(super) fn drain(&mut self) {
        self.forget_launch_once_welcomed();
        let mut end = None;
        if let Server::Live(c) = &self.server {
            for item in c.try_iter() {
                match item {
                    Incoming::Msg(msg) => self.inbox.push(msg),
                    Incoming::End(state) => end = Some(state),
                }
            }
        }
        let mut inbox = std::mem::take(&mut self.inbox);
        for msg in inbox.drain(..) {
            self.handle(msg);
        }
        self.inbox = inbox;
        if let Some(state) = end {
            self.take_end(state);
        }
    }

    #[allow(clippy::too_many_lines)] // one arm per message: the match names every variant
    pub(super) fn handle(&mut self, msg: ServerMsg) {
        match msg {
            ServerMsg::Workspace(ws) => self.set_workspace(ws),
            // Sent after each `SelectTab` (see `command`) and an empty
            // window's attach (see `empty_window`): the server has caught up
            // with the window's tab picks and attaches up to `id`.
            ServerMsg::Synced { id } => {
                self.windows.tab_synced(id);
                self.empty.synced(id);
            }
            ServerMsg::TermUpdate(u) => {
                let streamed = self.overview.as_ref().and_then(OverviewState::streamed);
                match self.mirror.update_route(u.term, streamed) {
                    UpdateRoute::Window => {}
                    UpdateRoute::Preview => {
                        self.apply_preview(&u);
                        self.seqs.push(u.seq);
                        return;
                    }
                    // Still acknowledged, so the server's pacing goes on.
                    UpdateRoute::Drop => {
                        self.seqs.push(u.seq);
                        return;
                    }
                }
                self.search_updated(&u);
                self.drop_redrawn_link(&u);
                if u.full || !u.changed.is_empty() || u.row_starts.is_some() {
                    self.expire_quick(u.term);
                }
                let view = self.mirror.term_or_new(u.term);
                if self
                    .selection
                    .current()
                    .is_some_and(|s| s.term == u.term && !view.selection_survives(s, &u))
                {
                    // The text under the selection's lines changed or was lost.
                    self.selection.clear();
                }
                let screen_changed = view.modes.alt_screen != u.modes.alt_screen;
                view.apply(&u);
                if screen_changed {
                    self.mirror.invalidate_layout();
                }
                self.select_mode_updated(u.term);
                self.seqs.push(u.seq);
                if let Some(ov) = &mut self.overview {
                    ov.own_updated(u.term);
                }
            }
            ServerMsg::SelectedText { text } => {
                if let Some((target, text)) = self.selection.copy_answered(text.into_string()) {
                    self.set_clipboard(target, text);
                }
            }
            ServerMsg::Span {
                term,
                request,
                range,
            } => self.apply_span(term, request, range),
            ServerMsg::QuickMatches {
                term,
                request,
                matches,
            } => self.quick_matches(term, request, matches.into_vec()),
            ServerMsg::Link {
                term,
                request,
                link,
            } => self.apply_link(term, request, link),
            ServerMsg::SearchResult {
                term,
                request,
                outcome,
            } => self.search_result(term, request, outcome),
            ServerMsg::SearchMatches {
                term,
                request,
                matches,
            } => self.search_matches(term, request, &matches),
            ServerMsg::ClosedSessions(list) => {
                self.mirror.set_closed(list.into_vec());
                if let Some(ov) = &mut self.overview {
                    ov.invalidate();
                }
            }
            ServerMsg::ForegroundBusy { term, busy } => {
                self.mirror.set_busy(term, busy);
            }
            ServerMsg::Notice { text } => self.show_server_notice(text.into()),
            ServerMsg::OpenWindow { workspace } => self.queue_window(workspace),
            ServerMsg::TabDropOffered { tab } => self.tab_drop_offered(tab),
            ServerMsg::Workspaces(list) => self.set_workspaces(list.into_vec()),
            ServerMsg::RepoOffer {
                term,
                repo,
                repo_name,
            } => self.offer_repo_move(term, repo.as_str(), &repo_name),
            msg @ (ServerMsg::Activity { term, .. } | ServerMsg::ActivityOutput { term, .. }) => {
                self.activity_message(term, &msg);
            }
            msg @ ServerMsg::AgentMessages { .. } => self.messages.apply(&msg),
            ServerMsg::ConsentRequest(v) => self.consent_request(v),
            ServerMsg::ConsentWithdrawn { adapter, about } => {
                self.consent_withdrawn(&adapter, about);
            }
            ServerMsg::Overview(view) => self.overview_view(view),
            ServerMsg::NeedsYou { count } => self.needs_you(count),
            ServerMsg::WittyMode { on } => self.server_witty_mode(on),
            msg @ (ServerMsg::Raise { .. }
            | ServerMsg::OverviewRequest(_)
            | ServerMsg::OpenOverview { .. }) => self.summoned(msg),
            ServerMsg::Upgrading => self.upgrading(),
            ServerMsg::Relaunch { exe, args } => self.relaunch_asked(&exe, args),
            ServerMsg::UpgradeAborted { text } => self.upgrade_aborted(text.into_string()),
            ServerMsg::CloseAsks {
                target,
                own,
                scratch,
            } => self.close_asks(target, own, scratch),
            ServerMsg::Installed { agents, shells } => {
                self.settings
                    .discover(crate::discovered::installed(agents, shells));
            }
            ServerMsg::GitExpired {
                workspace,
                tab,
                generation,
            } => {
                self.git.expired(workspace, tab, generation);
                self.ctx.request_repaint();
            }
            ServerMsg::GitChanged {
                workspace,
                tab,
                generation,
            } => {
                let now = self.ctx.input(|i| i.time);
                if self.git.changed(workspace, tab, generation, now) {
                    self.ctx.request_repaint();
                }
            }
            ServerMsg::GitEvent {
                workspace,
                tab,
                request,
                operation,
                event,
            } => {
                self.git.event(workspace, tab, request, operation, *event);
                self.ctx.request_repaint();
            }
            ServerMsg::GitResult {
                workspace,
                tab,
                request,
                answer,
            } => {
                if let Some(data) = self.git.result(workspace, tab, request, answer) {
                    self.mirror.git_label(tab, data, self.settings.get());
                }
                if let Some(recover) = self.git.resume(workspace, tab) {
                    self.send(recover);
                }
            }
            ServerMsg::LayoutPanels { workspace, choices } => {
                if self.mirror.workspace().is_some_and(|w| w.id == workspace) {
                    self.mirror.apply_layout_panels(&choices);
                }
            }
            ServerMsg::ClipboardQuestion {
                term,
                request,
                bytes,
            } => {
                self.ask_clipboard(term, request, bytes);
            }
            ServerMsg::ClipboardWrite {
                term,
                request,
                text,
            } => {
                self.apply_clipboard(term, request, text.into_string());
            }
            ServerMsg::HostingResult {
                workspace,
                tab,
                request,
                answer,
            } => {
                if let Some(next) = self.git.hosting_result(workspace, tab, request, *answer) {
                    self.send(next);
                }
                self.ctx.request_repaint();
            }
            ServerMsg::Placed {
                workspace,
                name,
                what,
                elsewhere,
            } => self.tab_placed(workspace, &name, what, elsewhere),
            // The connection's reader takes these itself and never passes them on (`conn`: the handshake's answer,
            // the ends, which arrive as `Incoming::End`, and `Exiting`, its flag); and a program's notification is
            // the tray's to show.
            ServerMsg::Welcome { .. }
            | ServerMsg::Incompatible { .. }
            | ServerMsg::WindowClosed
            | ServerMsg::HandedOff
            | ServerMsg::Exiting
            | ServerMsg::TerminalNotification(_) => {}
        }
    }

    /// Applies Witty mode `on` in this window (no save, no send), and
    /// tells the open Overview, whose preview takes the Paste chord only
    /// while it is on.
    pub(super) fn set_witty_mode(&mut self, on: bool) {
        self.witty_mode = on;
        if let Some(ov) = &mut self.overview {
            ov.set_bindings(&self.bindings, on);
        }
        self.ctx.request_repaint();
    }

    /// The count of what needs the user, for the window to show.
    fn needs_you(&mut self, count: u32) {
        self.mirror.set_needs_you(count);
        self.ctx.request_repaint();
    }

    /// Drops the link under the pointer, the file still waiting on the link worker or the pending
    /// request, when update `u` (not applied yet) changes the text of a cell it covers, moves its
    /// rows, or scrolls or resizes its terminal: the underline never sits on text that is no longer
    /// the link. A repaint with the same text keeps it (`crate::links`' rules).
    fn drop_redrawn_link(&mut self, u: &witty_protocol::TermUpdate) {
        if let Some(v) = self.mirror.term_mut(u.term) {
            self.links.update(u, |cells| v.cells_unchanged(cells, u));
        }
    }

    /// Applies the answer to a word-span request: the selection becomes the
    /// word (less a trailing `.`, `:` or `,`, see
    /// [`crate::term_view::TermView::trim_word_end`]), and, if the button is
    /// already up, is offered as PRIMARY. An
    /// answer for any other request changes nothing.
    fn apply_span(&mut self, term: TerminalId, request: u32, range: Option<PosRange>) {
        if !self.selection.span_answered(term, request) {
            return;
        }
        if self.apply_shell_span(term, request, range) {
            return;
        }
        let Some(sel) = self.selection.current_mut().filter(|s| s.term == term) else {
            return;
        };
        match range {
            Some(range) => {
                let range = self
                    .mirror
                    .term(term)
                    .map_or(range, |v| v.trim_word_end(range, sel.anchor));
                sel.apply_span(range);
            }
            // Nothing to select: drop the click the word was to grow from.
            None if sel.anchor == sel.head => self.selection.clear(),
            None => {}
        }
        if self.pointer.selection_drag().is_none()
            && let Some(sel) = self.selection.current().cloned()
        {
            self.request_text(&sel, CopyTarget::Primary);
        }
    }

    /// Shows a consent request now, or queues it behind the open dialog (the
    /// one already being asked is dropped). One that the user called up on the
    /// Messages page takes the page's place.
    fn consent_request(&mut self, v: witty_protocol::ConsentView) {
        let Some(v) = self.ask_over_messages(v) else {
            return;
        };
        let open = match self.dialog.as_ref() {
            None => OpenDialog::None,
            Some(super::Dialog::Consent(c)) => OpenDialog::Consent(&c.view),
            Some(_) => OpenDialog::Other,
        };
        if let Some(v) = self.consent_queue.arrive(open, v) {
            self.open_dialog(super::Dialog::Consent(super::consent::ConsentDialog::new(
                v,
            )));
        }
    }

    /// The server took a consent request back, open or waiting.
    fn consent_withdrawn(
        &mut self,
        adapter: &witty_protocol::WireText<{ witty_protocol::MAX_AGENT_ID }>,
        about: witty_protocol::ConsentAbout,
    ) {
        self.consent_queue.withdraw(adapter, about);
        if let Some(super::Dialog::Consent(c)) = self.dialog.as_ref()
            && crate::consent::is_for(&c.view, adapter, about)
        {
            self.close_withdrawn_dialog();
        }
    }

    /// Takes a new workspace view into the mirror ([`Mirror::set_workspace`]),
    /// then acts on what it changed: the renderer state of the terminals gone
    /// is queued for removal, the link under the pointer and the offer of a
    /// terminal no longer in the workspace go, and so does the message that a
    /// tab went to the workspace shown now, a selection (and its drag)
    /// that no tab and no shown scratch terminal holds ends (a hidden scratch
    /// terminal is kept, but not its selection), the scratch terminal takes
    /// the keyboard when it turns shown, the switcher and the Overview
    /// follow, and a keyboard mode whose terminal or tab went ends
    /// ([`Self::end_stale_mode`]).
    ///
    /// [`Mirror::set_workspace`]: crate::mirror::Mirror::set_workspace
    pub(super) fn set_workspace(&mut self, ws: WorkspaceView) {
        self.git.reconcile(&ws);
        let change = self.mirror.set_workspace(ws, self.settings.get());
        self.removed
            .extend(change.gone.iter().map(|&t| ViewKey::Terminal(t)));
        if change.workspace_changed {
            self.windows.forget_tab_pick();
        }
        let mirror = &self.mirror;
        if self
            .links
            .hover()
            .is_some_and(|h| !mirror.in_workspace(h.term))
        {
            self.links.drop_hover();
        }
        self.toasts.retain_terminals(|t| mirror.in_workspace(t));
        if let Some(ws) = mirror.workspace() {
            self.toasts.dismiss(About::Placed(ws.id));
        }
        if let Some(ws) = mirror.workspace()
            && self
                .selection
                .current()
                .is_some_and(|s| !selection_survives_scratch(s.term, ws))
        {
            self.selection.clear();
            self.pointer.end_selection_drag();
        }
        self.scratch_keyboard_after_view(change.scratch_shown);
        self.check_broadcast();
        self.reconcile_shell_target();
        if change.workspace_changed {
            self.refresh_switcher();
        }
        self.overview_workspace_changed();
        // After the Overview adopted a preview that joined this workspace.
        self.empty_window_attached();
        // A mode whose terminal or tab the view took away ends in this frame.
        self.end_stale_mode();
    }

    /// Marks the terminals in view seen (see [`crate::status::seen_to_send`]):
    /// the active tab's and the shown scratch terminal, while the window has
    /// window focus. `now` is the frame's time.
    ///
    /// Under the upgrade overlay nothing is sent, so nothing is taken as sent: the first frame after an abort sends
    /// the current state.
    pub(super) fn send_seen(&mut self, ctx: &egui::Context, now: Instant) {
        if self.upgrade.holds_input() {
            return;
        }
        let focused = super::window_has_focus(ctx);
        if self.overview.is_some() {
            // The overlay covers the panes: only its preview is in view.
            self.overview_seen(focused, now);
            return;
        }
        for msg in self.mirror.seen_to_send(focused) {
            self.send(msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::test_support::{split, term, term_view};
    use crate::selection::{SelKind, Selection};
    use witty_protocol::{Pos, ScreenView, SplitDir};

    fn p(offset: u32) -> Pos {
        Pos::new(ScreenView::Primary, 0, offset)
    }

    /// Terminal 1 showing `text` on its first row, with a double click's
    /// word request pending at offset `click`; returns the request id.
    fn clicked(text: &str, click: u32) -> (ClientApp, u32) {
        let mut app = ClientApp::for_test();
        app.show(split(SplitDir::Down, term(1), term(2)));
        let mut v = term_view(10, 3, 0, 0);
        for (cell, ch) in v.grid.row_mut(0).iter_mut().zip(text.chars()) {
            cell.text = ch.to_string();
        }
        app.add_term(term(1), v);
        app.add_term(term(2), term_view(10, 3, 0, 0));
        app.selection.set(Some(Selection::new(term(1), p(click))));
        app.request_span(term(1), p(click));
        let request = app.selection.pending_span().expect("a request").1;
        (app, request)
    }

    #[test]
    fn a_word_span_answer_drops_a_trailing_full_stop() {
        let (mut app, request) = clicked("x.rs.", 1);
        app.handle(ServerMsg::Span {
            term: term(1),
            request,
            range: Some(PosRange::new(p(0), p(4))),
        });
        let sel = app.selection.current().cloned().expect("the word");
        assert_eq!(
            (sel.anchor, sel.head, sel.kind),
            (p(0), p(3), SelKind::Word)
        );
    }
}
