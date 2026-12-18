//! An upgrade as an older server's window sees it: `Upgrading` (the overlay; dialogs, waiting requests and drags
//! go; nothing but `Detach` is sent), `Relaunch` (the token, then the link worker's `exec`), and `UpgradeAborted`
//! (the warning; every close confirms with the list of what ends, and no window opens).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use egui::{Align2, Color32, Id, Order, Sense};
use witty_platform::ActivationToken;
use witty_protocol::{
    ClientMsg, MAX_ARG, MAX_ARGS, TabId, TerminalId, WirePath, WireText, WireVec,
};

use super::super::link_worker::{Job, UpgradeHandle};
use super::super::raise::TokenClaim;
use super::super::{ClientApp, Confirmed, Dialog};
use crate::command::Command;
use crate::raise::Bring;
use crate::token_wait::TOKEN_POLL;
use crate::upgrade::{
    ABORTED_CLOSE, NO_DETACH, NO_NEW_WINDOW, OVERLAY_TEXT, OVERLAY_TITLE, RelaunchTicket,
    RelaunchTo, Relaunching, UPGRADE_SILENT, UPGRADING_WAIT, carried, close_list,
};

/// The text of the last paste in `events` (the clipboard's answer to a relaunch's read).
fn last_paste(events: &[egui::Event]) -> Option<String> {
    events.iter().rev().find_map(|e| match e {
        egui::Event::Paste(text) => Some(text.clone()),
        _ => None,
    })
}

impl ClientApp {
    /// `Upgrading`: the open dialog goes unanswered and requests waiting behind it go (the new server asks again
    /// where it needs an answer), launches still queued go (a window started now would find no server and start
    /// one), drags end, and the overlay covers the window; from now on only `Detach` is sent, and frame acks, the
    /// refresh rate and pane sizes are held for after an abort.
    pub(in crate::app) fn upgrading(&mut self) {
        tracing::info!("the server is upgrading: this window waits to be relaunched");
        // First, so nothing the steps below would send goes out.
        self.upgrade.upgrading(Instant::now());
        self.drop_dialog_on_reconnect();
        self.consent_queue.clear();
        self.reset_windows();
        self.end_every_drag();
        self.ctx.request_repaint();
    }

    /// From `logic`, at `now`: a window under the overlay whose connection ended (the older server gone without a
    /// word) or that has waited [`UPGRADING_WAIT`] leaves it; the connection's banner shows again, and for
    /// [`crate::AWAIT_SERVER`] a reconnect starts no server. A relaunch with the link worker is given up once it has
    /// waited [`UPGRADING_WAIT`], and the worker never runs it (a connection that ends meanwhile does not end the
    /// wait: the `exec` may yet come). Asks for a frame when the bound is due.
    pub(in crate::app) fn leave_silent_upgrade(&mut self, now: Instant) {
        if let Some(sent) = self.upgrade.relaunch_sent_at() {
            let waited = now.saturating_duration_since(sent);
            if waited < UPGRADING_WAIT {
                self.ctx
                    .request_repaint_after(UPGRADING_WAIT.saturating_sub(waited));
            } else {
                let e = format!(
                    "the relaunch did not run within {} s",
                    UPGRADING_WAIT.as_secs()
                );
                tracing::warn!(error = %e, "giving up on the relaunch");
                self.upgrade.give_up_relaunch();
                self.relaunch_failure_shown(&e);
            }
            return;
        }
        let Some(since) = self.upgrade.upgrading_since() else {
            return;
        };
        let ended = !matches!(self.server, super::super::Server::Live(_));
        let waited = now.saturating_duration_since(since);
        if !ended && waited < UPGRADING_WAIT {
            self.ctx
                .request_repaint_after(UPGRADING_WAIT.saturating_sub(waited));
            return;
        }
        tracing::warn!(
            ended,
            ?waited,
            "the upgrade went silent; leaving the overlay"
        );
        self.upgrade.serve();
        self.upgrade.hold_server_start(now);
        if !ended {
            self.release_paused_preview();
            self.show_notice(UPGRADE_SILENT);
            self.ask_held_closes();
        }
        self.ctx.request_repaint();
    }

    /// `Relaunch`: the window asks for the clipboard's text (to tell whether it still owns what it set) and waits
    /// for it and for its activation token, as a launch waits, then has its link worker replace the process with `exe`
    /// and `args`.
    pub(in crate::app) fn relaunch_asked(
        &mut self,
        exe: &WirePath,
        args: WireVec<WireText<MAX_ARG>, MAX_ARGS>,
    ) {
        tracing::info!(exe = exe.as_str(), "relaunching as the new build");
        self.reset_windows();
        let to = RelaunchTo::new(
            PathBuf::from(exe.as_str()),
            args.into_vec()
                .into_iter()
                .map(WireText::into_string)
                .collect(),
        );
        let clipboard_asked = if self.upgrade.copied().is_some() {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            Some(Instant::now())
        } else {
            None
        };
        self.upgrade
            .relaunching(Relaunching::new(to, clipboard_asked));
        self.ctx.request_repaint();
    }

    /// `UpgradeAborted`: the overlay goes, and the warning stays for the window's life. Frame acks, the refresh
    /// rate and pane sizes held under the overlay go out in the next frame. A close the server held and could not
    /// carry out asks now. The message where a tab went goes: its button could switch this window away.
    pub(in crate::app) fn upgrade_aborted(&mut self, text: String) {
        tracing::warn!(%text, "the upgrade aborted");
        let paused = self.upgrade.holds_input();
        self.upgrade.abort(text);
        if paused {
            self.release_paused_preview();
        }
        self.toasts.withdraw_placed();
        self.ask_held_closes();
        self.ctx.request_repaint();
    }

    /// From `logic`: a relaunch waiting for its token and the clipboard's answer runs once it has both (or their
    /// waits passed), as the oldest launch would. Returns whether one waits (the launch queue then waits too).
    pub(in crate::app) fn relaunch_step(&mut self, frame: &mut eframe::Frame) -> bool {
        let Some(mut r) = self.upgrade.take_relaunch() else {
            return false;
        };
        let now = Instant::now();
        if r.needs_token() {
            // The window's token source (the session's, else the toolkit's), as a launch takes it.
            let ready = self
                .raise
                .token_step(TokenClaim::Launch, r.wait(), frame, now);
            r.token_came(ready);
        }
        self.advance_relaunch(r, now);
        true
    }

    /// The part of [`Self::relaunch_step`] with no frame: the clipboard's answer (this frame's paste, scanned only
    /// while the read is outstanding) or its wait passed at `now`, then the relaunch itself once its token came;
    /// otherwise `r` waits on. A read given up leaves its late answer to be swallowed ([`Self::drop_stale_paste`]).
    pub(in crate::app) fn advance_relaunch(&mut self, mut r: Relaunching, now: Instant) {
        let pasted = if r.awaits_clipboard() {
            self.ctx.input(|i| last_paste(&i.events))
        } else {
            None
        };
        if let Some(asked) = r.read_clipboard(pasted, now) {
            self.upgrade.expect_stale_paste(asked + UPGRADING_WAIT);
        }
        if let Some((to, token, read)) = r.go() {
            self.relaunch(to, token, read.as_deref());
        } else {
            self.upgrade.relaunching(r);
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
    }

    /// From `logic`, at `now`: the paste a given-up clipboard read may still be answered with is taken out of the
    /// frame's events, so it reaches no terminal, search bar or Overview. Cleared by that paste or by the moment
    /// passing. Scans only while one is expected.
    pub(in crate::app) fn drop_stale_paste(&mut self, now: Instant) {
        let Some(until) = self.upgrade.stale_paste_until() else {
            return;
        };
        if now >= until {
            self.upgrade.stale_paste_done();
            return;
        }
        let dropped = self.ctx.input_mut(|i| {
            let at = i
                .events
                .iter()
                .position(|e| matches!(e, egui::Event::Paste(_)))?;
            i.events.remove(at);
            Some(())
        });
        if dropped.is_some() {
            tracing::debug!("dropped the late answer to a relaunch's clipboard read");
            self.upgrade.stale_paste_done();
        }
    }

    /// The relaunch waiting, with `token` as its activation token and the clipboard's wait passed (a test's
    /// stand-in for the token step).
    #[cfg(test)]
    pub(in crate::app) fn relaunch_for_test(&mut self, token: Option<ActivationToken>) {
        let Some(mut r) = self.upgrade.take_relaunch() else {
            panic!("no relaunch waits");
        };
        r.token_ready_for_test(token);
        let now = r
            .clipboard_asked_at()
            .map_or_else(Instant::now, |at| at + crate::upgrade::CLIPBOARD_READ_WAIT);
        self.advance_relaunch(r, now);
    }

    /// Hands the relaunch to the link worker, which replaces this window with the newer client, carrying the
    /// clipboard text it set while the clipboard (`read`) still holds it. The overlay stays meanwhile; a failure comes
    /// back to [`Self::relaunch_failed`], and with none within [`UPGRADING_WAIT`] the window gives it up
    /// ([`Self::leave_silent_upgrade`]).
    fn relaunch(&mut self, to: RelaunchTo, token: Option<ActivationToken>, read: Option<&str>) {
        let relaunch = to.relaunch(token, carried(self.upgrade.copied(), read));
        // First: a worker that is off answers at once, and its answer finds the relaunch in flight.
        let ticket = self.upgrade.relaunch_sent(Instant::now());
        self.link_worker.send(Job::Relaunch {
            port: UpgradeHandle(Arc::clone(&self.upgrader)),
            relaunch: Box::new(relaunch),
            ticket,
        });
        self.ctx.request_repaint();
    }

    /// The link worker's answer to the relaunch of `ticket`: it failed with `e`, and the window serves on
    /// ([`Self::relaunch_failure_shown`]). An answer to a relaunch no longer in flight (given up, or an earlier one) is
    /// only logged.
    pub(in crate::app) fn relaunch_failed(&mut self, ticket: &RelaunchTicket, e: &str) {
        if !self.upgrade.relaunch_in_flight(ticket) {
            tracing::warn!(error = %e, "a relaunch the window gave up on answered");
            return;
        }
        tracing::warn!(error = %e, "could not relaunch as the new build");
        self.upgrade.serve();
        self.relaunch_failure_shown(e);
    }

    /// A relaunch failed with `e`: says why where the banner shows a failed connect (the old server is gone; the
    /// terminals are the new server's), and for [`crate::AWAIT_SERVER`] a reconnect starts no server.
    fn relaunch_failure_shown(&mut self, e: &str) {
        self.upgrade.hold_server_start(Instant::now());
        self.connection_failed(format!(
            "Could not reopen this window as the new version: {e}. Its terminals run on in the new \
             version; launching Witty shows them."
        ));
    }

    /// Whether our current lists suggest that bringing `target` to the front would switch this window to it.
    /// When the Overview has closed, only the server can tell which window shows another terminal.
    pub(in crate::app) fn switches_to(&self, target: Bring) -> bool {
        let shown = match target {
            Bring::Terminal(term) => {
                self.mirror.in_workspace(term)
                    // The activation token can arrive after the Overview
                    // closed. Only the server still knows the target window.
                    || self.overview.as_ref().is_none_or(|ov| ov.shown(term))
            }
            Bring::Workspace(id) => {
                self.mirror.workspace().is_some_and(|ws| ws.id == id)
                    || self.workspace_list().iter().any(|w| w.id == id && w.shown)
            }
        };
        !shown && self.settings.get().workspaces.window_mode.switches()
    }

    /// From `logic`: says once that a message was held back after an aborted upgrade.
    pub(in crate::app) fn say_refused(&mut self) {
        if self.upgrade.take_refused() {
            self.show_notice(NO_DETACH);
        }
    }

    /// A close or window command after an aborted upgrade: closes confirm with the list of what ends, and no
    /// window opens. Returns whether `cmd` was taken here.
    pub(in crate::app) fn after_abort(&mut self, cmd: &Command) -> bool {
        if !self.upgrade.aborted() {
            return false;
        }
        match *cmd {
            Command::CloseWindow => self.ask_close_after_abort(),
            Command::NewWindow | Command::MoveTabToNewWindow(_) if !self.single_window() => {
                self.show_notice(NO_NEW_WINDOW);
            }
            Command::CloseTab(tab) => self.confirm_close_after_abort(|t| t == tab),
            Command::CloseOtherTabs(tab) => self.confirm_close_after_abort(|t| t != tab),
            Command::CloseTerminal(term) => self.confirm_pane_close_after_abort(term),
            _ => return false,
        }
        true
    }

    /// Closing the window after an aborted upgrade ends its workspace: asks first, with the list. A window with no
    /// workspace closes.
    pub(in crate::app) fn ask_close_after_abort(&mut self) {
        let Some(ws) = self.mirror.workspace() else {
            self.life.mark_detached();
            self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };
        let text = format!(
            "{ABORTED_CLOSE}\n{}",
            crate::end_workspace::window_question(ws, |t| self.is_busy(t))
        );
        let id = ws.id;
        self.open_dialog(Dialog::Confirm {
            text,
            ok: crate::end_workspace::OK,
            then: Confirmed::Send(vec![ClientMsg::EndWorkspace { workspace: id }]),
        });
    }

    /// Closing the tabs `which` passes after an aborted upgrade: always asks, with their titles.
    fn confirm_close_after_abort(&mut self, which: impl Fn(TabId) -> bool) {
        let Some(ws) = self.mirror.workspace() else {
            return;
        };
        let closed: Vec<_> = ws.tabs.iter().filter(|t| which(t.id)).collect();
        if closed.is_empty() {
            return;
        }
        let titles = closed
            .iter()
            .map(|t| t.title.to_string())
            .collect::<Vec<_>>();
        let msgs = closed
            .iter()
            .map(|t| ClientMsg::CloseTab { tab: t.id })
            .collect();
        let text = close_list(&titles);
        self.open_dialog(Dialog::Confirm {
            text,
            ok: "Close",
            then: Confirmed::Send(msgs),
        });
    }

    /// Closing the pane of `term` after an aborted upgrade: always asks, naming its tab.
    fn confirm_pane_close_after_abort(&mut self, term: TerminalId) {
        let title = self
            .mirror
            .workspace()
            .and_then(|ws| {
                ws.tabs.iter().find(|t| {
                    t.layout
                        .nodes
                        .iter()
                        .any(|n| matches!(n, witty_protocol::LayoutNode::Leaf(x) if *x == term))
                })
            })
            .map_or_else(|| "Scratch Terminal".to_owned(), |t| t.title.to_string());
        self.open_dialog(Dialog::Confirm {
            text: close_list(&[title]),
            ok: "Close",
            then: Confirmed::Send(vec![ClientMsg::CloseTerminal { term }]),
        });
    }

    /// The overlay over an older server's window while the upgrade runs: dims the whole window and says what is
    /// happening (painted on a foreground layer, so it shows from its first frame), and an area over everything
    /// takes the clicks meant for the menus and tabs (egui shows an area from its second frame). Keys and the
    /// panes' pointer are not routed at all meanwhile (`ui_frame`).
    pub(in crate::app) fn draw_upgrade_overlay(&self) {
        if !self.upgrade.holds_input() {
            return;
        }
        let screen = self.ctx.content_rect();
        egui::Area::new(Id::unique("witty-upgrade-overlay"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(&self.ctx, |ui| {
                ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            });
        let painter = self.ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::unique("witty-upgrade-veil"),
        ));
        painter.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
        let centre = screen.center();
        painter.text(
            centre - egui::vec2(0.0, 14.0),
            Align2::CENTER_CENTER,
            OVERLAY_TITLE,
            egui::FontId::proportional(20.0),
            Color32::WHITE,
        );
        painter.text(
            centre + egui::vec2(0.0, 14.0),
            Align2::CENTER_CENTER,
            OVERLAY_TEXT,
            egui::FontId::proportional(14.0),
            Color32::from_gray(220),
        );
    }
}
