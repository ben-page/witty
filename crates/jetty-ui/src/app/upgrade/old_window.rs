//! An upgrade as an older server's window sees it: `Upgrading` (the overlay; dialogs, waiting requests and drags
//! go; nothing but `Detach` is sent), `Relaunch` (the token, then the `exec`), and `UpgradeAborted` (the warning;
//! every close confirms with the list of what ends, and no window opens).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Id, Order, Sense};
use jetty_platform::ActivationToken;
use jetty_protocol::{
    ClientMsg, MAX_ARG, MAX_ARGS, TabId, TerminalId, WirePath, WireText, WireVec,
};

use super::super::raise::TokenClaim;
use super::super::{ClientApp, Confirmed, Dialog};
use super::{CarriedText, Old, Relaunch};
use crate::command::Command;
use crate::token_wait::{Answer, TOKEN_POLL, TOKEN_WAIT, TokenWait, TokenWaiter};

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
struct RelaunchTo {
    exe: PathBuf,
    args: Vec<String>,
}

/// The relaunch waiting for its activation token: one item at most.
#[derive(Default)]
struct RelaunchWait(Option<TokenWait<RelaunchTo>>);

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

/// How long a window stays under the overlay with no word from its server: past the older server's own bounds
/// from its `Upgrading` to its `Relaunch` (the state part's two waits of 10 s, the windows' relaunch flush of 2 s and
/// the `Released` send's 1 s), with room to spare. When it passes, the window leaves the overlay and serves on.
pub(in crate::app) const UPGRADING_WAIT: Duration = Duration::from_secs(30);
/// How long a relaunch waits for the clipboard's text, read back to tell whether this window still owns it (as
/// long as a launch waits for its activation token).
pub(in crate::app) const CLIPBOARD_READ_WAIT: Duration = TOKEN_WAIT;
/// Said when the window leaves the overlay because the bound passed.
pub(super) const UPGRADE_SILENT: &str =
    "The upgrade did not finish in time. This window serves on with the build it runs on.";
/// Said when a message that would leave this window's terminals unseen is held back after an aborted upgrade.
pub(super) const NO_DETACH: &str = "Moving terminals out of this window is off: they could not move to the new \
     version.";

/// The clipboard's text, read back for a relaunch.
#[derive(Debug, PartialEq, Eq)]
enum ClipboardRead {
    /// Asked for at this moment; no answer yet.
    Asked(Instant),
    /// The clipboard holds this text.
    Read(String),
    /// No answer in time (an empty clipboard, a hidden window, another owner that would not say).
    Unread,
}

/// A relaunch on its way: its token wait, where it goes once the token came, and the clipboard's answer.
pub(super) struct Relaunching {
    wait: RelaunchWait,
    /// Where it goes, with its token, once the token came (or its wait passed).
    ready: Option<(RelaunchTo, Option<ActivationToken>)>,
    clipboard: ClipboardRead,
}

impl Relaunching {
    /// Takes the clipboard's text from this frame's `events` (a paste the window asked for), or gives up on it
    /// once [`CLIPBOARD_READ_WAIT`] has passed at `now`.
    fn read_clipboard(&mut self, events: &[egui::Event], now: Instant) {
        let ClipboardRead::Asked(at) = self.clipboard else {
            return;
        };
        let pasted = events.iter().rev().find_map(|e| match e {
            egui::Event::Paste(text) => Some(text.clone()),
            _ => None,
        });
        self.clipboard = match pasted {
            Some(text) => ClipboardRead::Read(text),
            None if now.saturating_duration_since(at) >= CLIPBOARD_READ_WAIT => {
                ClipboardRead::Unread
            }
            None => return,
        };
    }

    /// The relaunch, once both its token and the clipboard have answered (or their waits passed).
    fn go(&mut self) -> Option<(RelaunchTo, Option<ActivationToken>, Option<String>)> {
        if matches!(self.clipboard, ClipboardRead::Asked(_)) {
            return None;
        }
        let (to, token) = self.ready.take()?;
        let read = match std::mem::replace(&mut self.clipboard, ClipboardRead::Unread) {
            ClipboardRead::Read(text) => Some(text),
            ClipboardRead::Asked(_) | ClipboardRead::Unread => None,
        };
        Some((to, token, read))
    }
}

/// What a relaunch carries: the clipboard text this window set, only while the clipboard still holds it (`read`,
/// as egui hands a paste over: line ends made `\n`). The primary selection is never carried: egui cannot read it
/// back, so this window cannot tell whether it still owns it.
fn carried(copied: Option<&str>, read: Option<&str>) -> CarriedText {
    let owns = |text: &str| read == Some(text.replace("\r\n", "\n").as_str());
    CarriedText {
        clipboard: copied.filter(|t| owns(t)).map(str::to_owned),
        primary: None,
    }
}

impl ClientApp {
    /// `Upgrading`: the open dialog goes unanswered and requests waiting behind it go (the new server asks again
    /// where it needs an answer), launches still queued go (a window started now would find no server and start
    /// one), drags end, and the overlay covers the window; from now on only `Detach` is sent, and frame acks, the
    /// refresh rate and pane sizes are held for after an abort.
    pub(in crate::app) fn upgrading(&mut self) {
        tracing::info!("the server is upgrading: this window waits to be relaunched");
        // First, so nothing the steps below would send goes out.
        self.upgrade.set_old(Old::Upgrading(Instant::now()));
        self.drop_dialog_on_reconnect();
        self.consent_queue.clear();
        self.reset_windows();
        self.end_every_drag();
        self.ctx.request_repaint();
    }

    /// From `logic`, at `now`: a window under the overlay whose link ended (the older server gone without a word)
    /// or that has waited [`UPGRADING_WAIT`] leaves it; the link's banner shows again, and for
    /// [`crate::AWAIT_SERVER`] a reconnect starts no server. Asks for a frame when the bound is due.
    pub(in crate::app) fn leave_silent_upgrade(&mut self, now: Instant) {
        let Old::Upgrading(since) = self.upgrade.old else {
            return;
        };
        let ended = !matches!(self.link, super::super::Link::Live(_));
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
        self.upgrade.set_old(Old::Serving);
        self.upgrade.hold_server_start(now);
        if !ended {
            self.show_notice(UPGRADE_SILENT);
        }
        self.ctx.request_repaint();
    }

    /// `Relaunch`: the window asks for the clipboard's text (to tell whether it still owns what it set) and waits
    /// for it and for its activation token, as a launch waits, then replaces itself with `exe` and `args`.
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
        let clipboard = if self.upgrade.copied.is_some() {
            self.ctx
                .send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            ClipboardRead::Asked(Instant::now())
        } else {
            ClipboardRead::Unread
        };
        self.upgrade.set_old(Old::Relaunching(Relaunching {
            wait: RelaunchWait(Some(TokenWait::new(to))),
            ready: None,
            clipboard,
        }));
        self.ctx.request_repaint();
    }

    /// `UpgradeAborted`: the overlay goes, and the warning stays for the window's life. Frame acks, the refresh
    /// rate and pane sizes held under the overlay go out in the next frame.
    pub(in crate::app) fn upgrade_aborted(&mut self, text: String) {
        tracing::warn!(%text, "the upgrade aborted");
        self.upgrade.set_old(Old::Aborted(text));
        self.ctx.request_repaint();
    }

    /// From `logic`: a relaunch waiting for its token and the clipboard's answer runs once it has both (or their
    /// waits passed), as the oldest launch would. Returns whether one waits (the launch queue then waits too).
    pub(in crate::app) fn relaunch_step(&mut self, frame: &mut eframe::Frame) -> bool {
        let Some(mut r) = self.upgrade.take_relaunch() else {
            return false;
        };
        let now = Instant::now();
        let events = self.ctx.input(|i| i.events.clone());
        r.read_clipboard(&events, now);
        if r.ready.is_none() {
            r.ready = if self.raise.can_activate() {
                self.raise
                    .token_step(TokenClaim::Launch, &mut r.wait, frame, now)
            } else {
                let answer = Answer::from_text(frame.take_activation_token().as_deref());
                let out = r.wait.poll(answer, now);
                if r.wait.token_request(now) {
                    frame.request_activation_token();
                }
                out
            };
        }
        if let Some((to, token, read)) = r.go() {
            self.relaunch(to, token, read.as_deref());
        } else {
            self.upgrade.set_old(Old::Relaunching(r));
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
        true
    }

    /// The relaunch waiting, taken with `token` and whatever the clipboard said by now (a test's stand-in for
    /// [`Self::relaunch_step`]'s waits).
    #[cfg(test)]
    pub(in crate::app) fn relaunch_for_test(&mut self, token: Option<ActivationToken>) {
        let Some(mut r) = self.upgrade.take_relaunch() else {
            panic!("no relaunch waits");
        };
        let events = self.ctx.input(|i| i.events.clone());
        r.read_clipboard(&events, Instant::now());
        let Some(wait) = r.wait.0.take() else {
            panic!("the relaunch went already");
        };
        let (to, _) = wait.go(Answer::NotYet);
        let read = match r.clipboard {
            ClipboardRead::Read(text) => Some(text),
            ClipboardRead::Asked(_) | ClipboardRead::Unread => None,
        };
        self.relaunch(to, token, read.as_deref());
    }

    /// Replaces this window with the newer client, carrying the clipboard text it set while the clipboard (`read`)
    /// still holds it; when that fails, says why where the banner shows a failed connect (the old server is gone;
    /// the terminals are the new server's), and for [`crate::AWAIT_SERVER`] a reconnect starts no server.
    fn relaunch(&mut self, to: RelaunchTo, token: Option<ActivationToken>, read: Option<&str>) {
        let relaunch = Relaunch {
            exe: to.exe,
            args: to.args,
            activation_token: token,
            carried: carried(self.upgrade.copied.as_deref(), read),
        };
        let e = self.upgrader.relaunch(relaunch);
        tracing::warn!(error = %e, "could not relaunch as the new build");
        self.upgrade.set_old(Old::Serving);
        self.upgrade.hold_server_start(Instant::now());
        self.link_failed(format!(
            "Could not reopen this window as the new version: {e}. Its terminals run on in the new \
             version; launching Jetty shows them."
        ));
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
