//! An upgrade as an older server's window sees it: `Upgrading` (the overlay; dialogs, waiting requests and drags
//! go; nothing but `Detach` is sent), `Relaunch` (the token, then the `exec`), and `UpgradeAborted` (the warning;
//! every close confirms with the list of what ends, and no window opens).

use std::path::PathBuf;
use std::time::Instant;

use egui::{Align2, Color32, Id, Order, Sense};
use jetty_platform::ActivationToken;
use jetty_protocol::{
    ClientMsg, MAX_ARG, MAX_ARGS, TabId, TerminalId, WirePath, WireText, WireVec,
};

use super::super::raise::TokenClaim;
use super::super::{ClientApp, Confirmed, Dialog};
use super::{Old, Relaunch};
use crate::command::Command;
use crate::token_wait::{Answer, TOKEN_POLL, TokenWait, TokenWaiter};

/// The text the overlay shows over an older server's window while the upgrade runs.
pub(super) const OVERLAY_TITLE: &str = "Upgrading Jetty…";
/// The overlay's second line.
pub(super) const OVERLAY_TEXT: &str =
    "This window reopens as the new version. Its terminals keep running.";
/// Said when New Window (or a window the server opens) is asked for after an aborted upgrade.
pub(in crate::app) const NO_NEW_WINDOW: &str =
    "New windows are off: this window's terminals could not move to the new version.";
/// What an aborted upgrade's warning adds to the server's text.
pub(super) const ABORTED_TAIL: &str =
    "Closing this window ends its terminals, and New Window is off.";
/// The first line of every close's question after an aborted upgrade.
pub(super) const ABORTED_CLOSE: &str =
    "This window's terminals could not move to the new version, so closing ends them.";

/// What a relaunch needs once its token has come: where to go.
#[derive(Debug)]
pub(super) struct RelaunchTo {
    exe: PathBuf,
    args: Vec<String>,
}

/// The relaunch waiting for its activation token: one item at most.
#[derive(Default)]
pub(super) struct RelaunchWait(Option<TokenWait<RelaunchTo>>);

impl TokenWaiter for RelaunchWait {
    type Out = (RelaunchTo, Option<ActivationToken>);

    fn poll(&mut self, answer: Answer, now: Instant) -> Option<Self::Out> {
        if !self.0.as_ref()?.due(&answer, now) {
            return None;
        }
        Some(self.0.take()?.go(answer))
    }

    fn token_request(&mut self, now: Instant) -> bool {
        self.0.as_mut().is_some_and(|w| w.ask(now))
    }
}

impl ClientApp {
    /// `Upgrading`: the open dialog goes unanswered and requests waiting behind it go (the new server asks again
    /// where it needs an answer), drags end, and the overlay covers the window; from now on only `Detach` is sent.
    pub(in crate::app) fn upgrading(&mut self) {
        tracing::info!("the server is upgrading: this window waits to be relaunched");
        // First, so nothing the steps below would send goes out.
        self.upgrade.set_old(Old::Upgrading);
        self.drop_dialog_on_reconnect();
        self.consent_queue.clear();
        self.end_every_drag();
        self.ctx.request_repaint();
    }

    /// `Relaunch`: the window waits for its activation token as a launch does, then replaces itself with `exe`
    /// and `args`. Launches still queued are the old server's: they go.
    pub(in crate::app) fn relaunch_asked(
        &mut self,
        exe: &WirePath,
        args: WireVec<WireText<MAX_ARG>, MAX_ARGS>,
    ) {
        tracing::info!(exe = exe.as_str(), "relaunching as the new build");
        self.reset_windows();
        let to = RelaunchTo {
            exe: PathBuf::from(exe.as_str()),
            args: args
                .into_vec()
                .into_iter()
                .map(WireText::into_string)
                .collect(),
        };
        self.upgrade
            .set_old(Old::Relaunching(RelaunchWait(Some(TokenWait::new(to)))));
        self.ctx.request_repaint();
    }

    /// `UpgradeAborted`: the overlay goes, and the warning stays for the window's life.
    pub(in crate::app) fn upgrade_aborted(&mut self, text: String) {
        tracing::warn!(%text, "the upgrade aborted");
        self.upgrade.set_old(Old::Aborted(text));
        self.ctx.request_repaint();
    }

    /// From `logic`: a relaunch waiting for its token runs once it has one (or after the wait), as the oldest
    /// launch would. Returns whether one waits (the launch queue then waits too).
    pub(in crate::app) fn relaunch_step(&mut self, frame: &mut eframe::Frame) -> bool {
        let Some(mut wait) = self.upgrade.take_relaunch() else {
            return false;
        };
        let now = Instant::now();
        let out = if self.raise.can_activate() {
            self.raise
                .token_step(TokenClaim::Launch, &mut wait, frame, now)
        } else {
            let answer = Answer::from_text(frame.take_activation_token().as_deref());
            let out = wait.poll(answer, now);
            if wait.token_request(now) {
                frame.request_activation_token();
            }
            out
        };
        if let Some((to, token)) = out {
            self.relaunch(to, token);
        } else {
            self.upgrade.set_old(Old::Relaunching(wait));
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
        true
    }

    /// The relaunch waiting, taken with `token` (a test's stand-in for [`Self::relaunch_step`]'s frames).
    #[cfg(test)]
    pub(in crate::app) fn relaunch_for_test(&mut self, token: Option<ActivationToken>) {
        let Some(RelaunchWait(Some(wait))) = self.upgrade.take_relaunch() else {
            panic!("no relaunch waits");
        };
        let (to, _) = wait.go(Answer::NotYet);
        self.relaunch(to, token);
    }

    /// Replaces this window with the newer client; when that fails, says why where the banner shows a failed
    /// connect (the old server is gone; the terminals are the new server's).
    fn relaunch(&mut self, to: RelaunchTo, token: Option<ActivationToken>) {
        let relaunch = Relaunch {
            exe: to.exe,
            args: to.args,
            activation_token: token,
            carried: self.upgrade.copied.clone(),
        };
        let e = self.upgrader.relaunch(relaunch);
        tracing::warn!(error = %e, "could not relaunch as the new build");
        self.upgrade.set_old(Old::Serving);
        self.link_failed(format!(
            "Could not reopen this window as the new version: {e}. Its terminals run on in the new \
             version; launching Jetty shows them."
        ));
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
                        .any(|n| matches!(n, jetty_protocol::LayoutNode::Leaf(x) if *x == term))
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
        egui::Area::new(Id::unique("jetty-upgrade-overlay"))
            .order(Order::Foreground)
            .fixed_pos(screen.min)
            .interactable(true)
            .show(&self.ctx, |ui| {
                ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
            });
        let painter = self.ctx.layer_painter(egui::LayerId::new(
            Order::Foreground,
            Id::unique("jetty-upgrade-veil"),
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

/// A close's question after an aborted upgrade, listing the tabs (`titles`) that end.
fn close_list(titles: &[String]) -> String {
    let mut q = format!("{ABORTED_CLOSE} This ends:\n");
    for title in titles {
        q.push_str("  ");
        q.push_str(if title.is_empty() {
            "(untitled)"
        } else {
            title
        });
        q.push('\n');
    }
    q
}
