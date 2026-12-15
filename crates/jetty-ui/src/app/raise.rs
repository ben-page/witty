//! Raising windows: this window when the server asks (`Raise`) or when it claims a tab another window dropped (with a
//! token from its own token source), the window showing a terminal or workspace the Overview opens (`Reveal` or
//! `RaiseWorkspace` with an activation token from this window), and reporting this window's focus (`WindowFocused`).
//!
//! On Wayland a window cannot raise itself without a token, and winit's own tokens carry no input serial, so
//! compositors with focus stealing prevention ignore them. The window keeps the platform's [`WindowSession`]
//! ([`jetty_platform::window_session`], created at its first frame; the Wayland or the X11 session), whose
//! [`TokenSource`](jetty_platform::TokenSource) makes tokens that carry the latest input on this window (Wayland only;
//! without one the window makes tokens through eframe, [`ToolkitTokens`]: on X11 winit's startup ids), and its
//! [`Activator`] activates this window with a token another one obtained (`None` without `xdg_activation_v1`). Without
//! an activator, without a token, or with a token the activator refuses (on X11 one with no `_TIME`), a `Raise` asks
//! for attention through egui; after an activation the window sends no `Focus`, waits up to
//! [`FOCUS_WAIT`](crate::raise::FOCUS_WAIT) for focus, and asks for attention if none comes. The session runs on
//! eframe's thread only, is pumped once per frame, and is closed when the window closes. It is also the window's key
//! tap ([`RaiseUi::key_tap`], ADR-0033).
//!
//! The window's token claims (who asked the token source, and the steps that ask, take and give up) are the child
//! module `tokens`.
// A match on a wire enum names every variant, so a new variant is a compile error here (#198).
#![deny(clippy::wildcard_enum_match_arm)]

use std::time::{Duration, Instant};

use jetty_platform::raw_window_handle::HasDisplayHandle;
use jetty_platform::{ActivationToken, Activator, KeyTap, WindowSession};
use jetty_protocol::{ClientMsg, ServerMsg};

mod tokens;

use super::ClientApp;
use super::toolkit_tokens::ToolkitTokens;
use crate::ConnState;
use crate::focus_report::WindowFocusReport;
use crate::raise::{
    Bring, FocusWait, RaisePlan, RevealWait, SelfRaiseWait, Summons, raise_plan, summons,
};
use crate::token_wait::TOKEN_POLL;
use tokens::Claim;
pub(super) use tokens::TokenClaim;

/// The window's side of raising.
#[derive(Default)]
pub(super) struct RaiseUi {
    /// The window's platform session; `None` until the first frame, where
    /// no implementation applies, or once closed.
    session: Option<Box<dyn WindowSession>>,
    /// Whether creating the session was tried (once per window).
    tried: bool,
    /// The toolkit's tokens, the token source when the session has none.
    toolkit: ToolkitTokens,
    /// A `Raise` to carry out, the latest one winning.
    raise: Option<PendingRaise>,
    /// A `Reveal` or `RaiseWorkspace` waiting for its token.
    reveal: RevealWait,
    /// This window's own raise (it claimed a dropped tab) waiting for its token.
    self_raise: SelfRaiseWait,
    /// The one token request in flight on the token source (see [`Claim`]).
    claim: Option<Claim>,
    /// What was last reported with `WindowFocused`.
    window_focus: WindowFocusReport,
    /// The wait for window focus after an activation.
    focus_wait: FocusWait,
}

impl RaiseUi {
    /// Forgets what belongs to a server that is gone (its terminal ids and
    /// raises); the next connection gets this window's focus again. The claim
    /// ends: a token asked for or arrived is no one's now, and an answer to it
    /// reaches no one (see [`Claim`]).
    pub(super) fn reset(&mut self) {
        self.raise = None;
        self.reveal = RevealWait::default();
        self.self_raise = SelfRaiseWait::default();
        self.claim = None;
        self.toolkit.forget();
        self.window_focus = WindowFocusReport::default();
        self.focus_wait.clear();
    }

    /// The key tap: the window session's when there is a session, else
    /// `other` (the app's `NoKeyTap`, or a test's tap).
    pub(super) fn key_tap<'a>(&'a mut self, other: &'a mut dyn KeyTap) -> &'a mut dyn KeyTap {
        match &mut self.session {
            Some(session) => session.keys(),
            None => other,
        }
    }

    /// The window session's activator, when it has one.
    fn activator(&mut self) -> Option<&mut dyn Activator> {
        self.session.as_deref_mut()?.activator()
    }

    /// Whether this window can raise itself with a token.
    pub(super) fn can_activate(&mut self) -> bool {
        self.activator().is_some()
    }

    /// Carries out a `Raise` that arrived ([`raise_plan`]) at `now`, when the window `focused` or not: an
    /// activation sends no command (no `Focus`: the window manager decides) and starts the wait for focus
    /// ([`focus_step`](Self::focus_step)), unless the window already has focus; anything else asks for
    /// attention at once. Any new `Raise` ends the wait of an earlier one, so at most one request for
    /// attention follows the newest. `None` when no `Raise` is pending.
    fn raise_now(
        &mut self,
        window: &dyn HasDisplayHandle,
        now: Instant,
        focused: bool,
    ) -> Option<egui::ViewportCommand> {
        let PendingRaise { token } = self.raise.take()?;
        self.focus_wait.clear();
        let plan = raise_plan(token, self.can_activate());
        let activated = match &plan {
            // The protocol's token rule and the platform's are one rule, `jetty_core::valid_activation_token`, so a
            // planned token always converts.
            RaisePlan::Activate(t) => self.activate_with(window, ActivationToken::new(t).as_ref()),
            RaisePlan::Attention => false,
        };
        tracing::debug!(?plan, activated, "raising the window");
        if activated {
            self.focus_wait.start(now, focused);
            None
        } else {
            Some(ATTENTION_COMMAND)
        }
    }

    /// One frame of the wait for focus at `now`, when the window `focused` or not: focus ends the wait (a later loss
    /// does not restart it); [`FOCUS_WAIT`](crate::raise::FOCUS_WAIT) without it ends the wait with a request for
    /// attention.
    ///
    /// Logs how the wait ended and after how long, to measure how long a window manager takes to grant a raise.
    fn focus_step(&mut self, now: Instant, focused: bool) -> Option<egui::ViewportCommand> {
        let waited = self.focus_wait.waited(now);
        let due = self.focus_wait.attention_due(now, focused);
        if let Some(waited) = waited {
            if due {
                tracing::debug!(
                    ?waited,
                    "no window focus after the activation: asking for attention"
                );
            } else if focused {
                tracing::debug!(?waited, "the activation brought window focus");
            }
        }
        due.then_some(ATTENTION_COMMAND)
    }

    /// How long until the wait for focus is due at `now`; `None` when none waits.
    fn focus_due_in(&self, now: Instant) -> Option<Duration> {
        self.focus_wait.due_in(now)
    }

    /// Brings `target` in another window: waits for a token (the window can always ask for one: the
    /// toolkit's is the fallback), going without after [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT)
    /// where none comes (see [`RevealWait::start`]).
    fn start_reveal(&mut self, target: Bring) -> Vec<ClientMsg> {
        self.reveal.start(target)
    }

    /// Raises this window after it claims a dropped tab, whether or not it has focus (under focus-follows-mouse the
    /// claiming window can have focus and still sit below the window the tab came from; an activation of a focused
    /// window starts no focus wait): with an activator it waits for a token of its own, asked of its token source
    /// ([`self_raise_step`](Self::self_raise_step)); without one it asks for attention at once.
    fn start_self_raise(&mut self) -> Option<egui::ViewportCommand> {
        if !self.can_activate() {
            return Some(ATTENTION_COMMAND);
        }
        self.self_raise.start();
        None
    }

    /// One frame of this window's own raise at `now`, when the window `focused` or not
    /// ([`token_step`](Self::token_step)): asks for its token when no other request holds the token source; once the
    /// token arrives activates with it and starts the wait for focus, as a `Raise` does; without a token after
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT), or when the activation fails, asks for attention.
    fn self_raise_step(
        &mut self,
        window: &dyn HasDisplayHandle,
        now: Instant,
        focused: bool,
    ) -> Option<egui::ViewportCommand> {
        // Lent out while the step runs, as the reveal is ([`Self::reveal_step`]).
        let mut wait = std::mem::take(&mut self.self_raise);
        let token = self.token_step(TokenClaim::SelfRaise, &mut wait, window, now);
        self.self_raise = wait;
        let activated = self.activate_with(window, token?.as_ref());
        tracing::debug!(activated, "raising the window that claimed a dropped tab");
        if activated {
            self.focus_wait.start(now, focused);
            None
        } else {
            Some(ATTENTION_COMMAND)
        }
    }

    /// Activates this window with `token` through the session's activator: `false` without a token, without an
    /// activator (the X11 session has none while its connection is lost, until its backoff is due), or when the
    /// activation fails.
    fn activate_with(
        &mut self,
        window: &dyn HasDisplayHandle,
        token: Option<&ActivationToken>,
    ) -> bool {
        match (token, self.activator()) {
            (Some(token), Some(a)) => a
                .activate(window, token)
                .inspect_err(|e| tracing::warn!(error = %e, "could not activate the window"))
                .is_ok(),
            _ => false,
        }
    }

    /// One frame of the reveal wait at `now` ([`token_step`](Self::token_step)):
    /// asks for a pending reveal's token when no launch holds the request.
    /// Returns the `Reveal` or `RaiseWorkspace` to send, with its token or
    /// without after [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT).
    fn reveal_step(&mut self, window: &dyn HasDisplayHandle, now: Instant) -> Option<ClientMsg> {
        // Lent out while the step runs (moving it allocates nothing): the step reads the claim, and only a
        // launch's step reads the reveal ([`Self::may_ask`]).
        let mut reveal = std::mem::take(&mut self.reveal);
        let msg = self.token_step(TokenClaim::Reveal, &mut reveal, window, now);
        self.reveal = reveal;
        msg
    }
}

/// A request for the user's attention: what a raise that cannot or did not activate the window sends.
const ATTENTION_COMMAND: egui::ViewportCommand =
    egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational);

/// A `Raise` the window has not carried out yet.
struct PendingRaise {
    /// Its activation token.
    token: Option<String>,
}

impl ClientApp {
    /// Carries out what the server summons this window to do (see
    /// [`summons`]).
    pub(super) fn summoned(&mut self, msg: ServerMsg) {
        match summons(msg) {
            Some(Summons::Raise(token)) => self.raise.raise = Some(PendingRaise { token }),
            Some(Summons::OpenOverlay(request)) => self.open_overview(request),
            Some(Summons::Launch(target)) => self.queue_launch(target),
            None => {}
        }
    }

    /// From `logic`, first thing each frame: creates the window session at
    /// the first frame, then pumps it (once per frame; on Wayland eframe's
    /// loop has read its events from the socket).
    pub(super) fn pump_window_session(&mut self, frame: &mut eframe::Frame) {
        if !std::mem::replace(&mut self.raise.tried, true) {
            self.raise.session = jetty_platform::window_session(frame)
                .inspect_err(|e| {
                    tracing::warn!(error = %e, "no window session: no activation or key tap");
                })
                .ok()
                .flatten();
            tracing::debug!(
                session = self.raise.session.is_some(),
                activation = self.raise.can_activate(),
                "window activation"
            );
        }
        if let Some(s) = &mut self.raise.session {
            s.pump(frame);
        }
        self.raise.toolkit.pump(frame);
    }

    /// From `logic`, after the server's messages (so the view a `Raise` follows is applied): raises this window for a
    /// `Raise` that arrived ([`raise_plan`]); a later `Raise` replaces an earlier one. After an activation it waits for
    /// the window to have focus, asks for attention once [`FOCUS_WAIT`](crate::raise::FOCUS_WAIT) passes without it,
    /// and repaints at that deadline so it is seen without input.
    pub(super) fn carry_out_raise(&mut self, frame: &eframe::Frame) {
        let now = Instant::now();
        let focused = super::window_has_focus(&self.ctx);
        let cmd = self
            .raise
            .raise_now(frame, now, focused)
            .or_else(|| self.raise.focus_step(now, focused));
        if let Some(cmd) = cmd {
            self.ctx.send_viewport_cmd(cmd);
        }
        if let Some(due) = self.raise.focus_due_in(now) {
            self.ctx.request_repaint_after(due);
        }
    }

    /// Raises this window, which has just claimed a tab another window dropped (see
    /// [`RaiseUi::start_self_raise`]); [`Self::carry_out_self_raise`] asks for its token in the same frame when the
    /// window's token request is free. It raises even if the server then refuses the claim (another window claimed
    /// the tab first, or the tab is gone): the server sends no answer to a claim.
    pub(super) fn raise_after_claim(&mut self) {
        if let Some(cmd) = self.raise.start_self_raise() {
            self.ctx.send_viewport_cmd(cmd);
        }
    }

    /// From `logic`, after a dropped tab is claimed: one frame of this window's own raise
    /// ([`RaiseUi::self_raise_step`]). Keeps frames coming while its token is awaited (the token source is seen only
    /// when a frame pumps it), and repaints at the focus wait's deadline after an activation.
    pub(super) fn carry_out_self_raise(&mut self, frame: &eframe::Frame) {
        let now = Instant::now();
        let focused = super::window_has_focus(&self.ctx);
        if let Some(cmd) = self.raise.self_raise_step(frame, now, focused) {
            self.ctx.send_viewport_cmd(cmd);
        }
        if self.raise.self_raise.waiting() {
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
        if let Some(due) = self.raise.focus_due_in(now) {
            self.ctx.request_repaint_after(due);
        }
        self.repaint_for_unsent_ask();
    }

    /// Raises the window showing `target` (the Overview's Open): asks for an
    /// activation token now, at the click or key (once a window launch's
    /// request ends, if one is in flight), and sends the `Reveal` or
    /// `RaiseWorkspace` when it arrives (see
    /// [`reveal_tokens`](Self::reveal_tokens)), or goes without one after
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT) where the toolkit never answers.
    pub(super) fn reveal_with_token(&mut self, target: Bring) {
        for m in self.raise.start_reveal(target) {
            self.send(m);
        }
    }

    /// After an ask made in `ui` or late in `logic`: the toolkit sends its request only at the next frame's
    /// pump, so asks for that frame at once instead of up to [`TOKEN_POLL`] later, which would eat into
    /// [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT).
    pub(super) fn repaint_for_unsent_ask(&self) {
        if self.raise.toolkit.unsent() {
            self.ctx.request_repaint();
        }
    }

    /// Closes a window with no workspace once its `Reveal` or
    /// `RaiseWorkspace` (if one waits for its token) is sent.
    pub(super) fn close_after_reveal(&mut self) {
        if self.raise.reveal.close_window() {
            self.close_empty_window();
        }
    }

    /// From the end of `logic` and of `ui` (the frame of the click or key): takes a token that
    /// arrived, asks for a pending reveal's token, sends the `Reveal` or `RaiseWorkspace` (with its
    /// token, or without after [`TOKEN_WAIT`](crate::token_wait::TOKEN_WAIT)), and closes the
    /// window if it waited for that. Keeps frames coming while a token is awaited: the session sees
    /// its answer only when a frame pumps it.
    pub(super) fn reveal_tokens(&mut self, frame: &eframe::Frame) {
        if let Some(m) = self.raise.reveal_step(frame, Instant::now()) {
            self.send(m);
        }
        if self.raise.reveal.take_close() {
            self.close_empty_window();
        }
        if self.raise.reveal.waiting() {
            self.ctx.request_repaint_after(TOKEN_POLL);
        }
        self.repaint_for_unsent_ask();
    }

    /// From `logic`: tells the server when this window's focus changes, and
    /// once each connection is ready.
    /// Under the upgrade overlay nothing is sent, so nothing is taken as sent.
    pub(super) fn report_window_focus(&mut self, ctx: &egui::Context) {
        if self.upgrade.holds_input() {
            return;
        }
        let focused = super::window_has_focus(ctx);
        let ready = self.conn_state() == Some(ConnState::Ready);
        if let Some(m) = self.raise.window_focus.update(focused, ready) {
            self.send(m);
        }
    }

    /// From `logic`: the window is closing (a close request is in this
    /// frame's input, from the user or from a `Close` sent earlier): the
    /// window session releases its platform objects while the window is still
    /// open (the Wayland session leaks them on a plain drop).
    pub(super) fn close_session_if_closing(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested())
            && let Some(s) = self.raise.session.take()
        {
            // A request in flight on the session's token source goes with it, and so does the window's own raise.
            self.raise.claim = None;
            self.raise.self_raise = SelfRaiseWait::default();
            self.raise.toolkit.forget();
            s.close(frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::FrameIn;
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use jetty_platform::raw_window_handle::DisplayHandle;

    use super::super::windows::{LaunchQueue, flush_launches, launch_step};
    use super::super::{OpenWindow, WindowLaunch};
    use jetty_protocol::{OverviewRequest, TerminalId, WireToken, WorkspaceId};

    use super::*;
    use crate::WindowTarget;
    use crate::raise::FOCUS_WAIT;
    use crate::token_wait::TOKEN_WAIT;
    use jetty_platform::TokenSource;

    /// Nothing to send now.
    const NONE: Vec<ClientMsg> = Vec::new();

    /// A raise that could not activate the window.
    const ATTENTION: egui::ViewportCommand =
        egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational);

    fn t(n: u64) -> Bring {
        Bring::Terminal(TerminalId::from(n))
    }

    fn reveal(target: Bring, activation_token: Option<&str>) -> ClientMsg {
        target.msg(activation_token.map(|t| WireToken::try_new(t).expect("a valid token")))
    }

    #[test]
    fn focus_changes_send_window_focused_once() {
        let mut f = WindowFocusReport::default();
        assert_eq!(f.update(true, false), None, "not connected yet");
        assert_eq!(
            f.update(true, true),
            Some(ClientMsg::WindowFocused { focused: true }),
            "once after connecting"
        );
        assert_eq!(f.update(true, true), None);
        assert_eq!(
            f.update(false, true),
            Some(ClientMsg::WindowFocused { focused: false })
        );
        assert_eq!(f.update(false, true), None);
        assert_eq!(f.update(true, false), None, "connection lost");
        // A new connection is told again.
        let mut raise = RaiseUi {
            window_focus: f,
            ..RaiseUi::default()
        };
        raise.reset();
        assert_eq!(
            raise.window_focus.update(false, true),
            Some(ClientMsg::WindowFocused { focused: false })
        );
    }

    /// A ready test app showing terminals 1 and 2, terminal 1 focused.
    fn showing_two_terminals() -> ClientApp {
        use super::super::test_support::{split, term};
        let mut app = ClientApp::for_test();
        app.show(split(jetty_protocol::SplitDir::Right, term(1), term(2)));
        app.mirror.focus(term(1));
        app
    }

    /// The terminal focus reports in `sent`.
    fn focus_reports(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::FocusReport { .. }))
            .cloned()
            .collect()
    }

    /// The `SetPrefs` in `sent`.
    fn set_prefs(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::SetPrefs(_)))
            .cloned()
            .collect()
    }

    fn focus_report(n: u64, focused: bool) -> ClientMsg {
        ClientMsg::FocusReport {
            term: TerminalId::from(n),
            focused,
        }
    }

    /// `settings` with a change that reaches the prefs, and one that does
    /// not.
    fn edited(settings: &jetty_config::Settings) -> jetty_config::Settings {
        let mut new = settings.clone();
        new.workspaces.auto_per_repo = !new.workspaces.auto_per_repo;
        new.tabs.style = jetty_config::TabStyle::Scroll;
        new
    }

    #[test]
    fn a_hidden_window_reports_terminal_focus_out() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(focus_reports(&app.take_sent()), [focus_report(1, true)]);
        // The window loses focus while hidden: only `logic` runs.
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(focus_reports(&app.take_sent()), [focus_report(1, false)]);
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(focus_reports(&app.take_sent()), [], "once");
    }

    #[test]
    fn a_hidden_window_applies_a_config_reload() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true).hidden());
        app.take_sent();
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        app.frame(FrameIn::idle().focused(true).hidden());
        assert_eq!(*app.settings.get(), new, "applied");
        assert_eq!(app.settings.tab_style(), jetty_config::TabStyle::Scroll);
        assert_eq!(
            set_prefs(&app.take_sent()),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))],
            "the server is told"
        );
    }

    #[test]
    fn hidden_window_work_happens_once_in_a_shown_window() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        let sent = app.take_sent();
        assert_eq!(focus_reports(&sent), [focus_report(1, true)]);
        assert_eq!(set_prefs(&sent).len(), 1, "the first prefs");
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        // `logic` then `ui` in one pass, the window losing focus.
        app.frame(FrameIn::idle().focused(false));
        let sent = app.take_sent();
        assert_eq!(focus_reports(&sent), [focus_report(1, false)]);
        assert_eq!(
            set_prefs(&sent),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))]
        );
        assert_eq!(*app.settings.get(), new);
        assert_eq!(app.test_port().unread(), 0, "the reload is taken");
    }

    #[test]
    fn a_hidden_window_reload_keeps_the_settings_dialogs_preview() {
        use jetty_config::{SettingValue, entry};
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true).hidden());
        app.take_sent();
        let d = super::super::Dialog::Settings(Box::new(
            super::super::settings_dialog::SettingsDialog::new(
                app.settings.get().clone(),
                app.settings.font_px(),
            ),
        ));
        assert!(app.open_dialog(d));
        let Some(super::super::Dialog::Settings(d)) = app.dialog.as_mut() else {
            panic!("no settings dialog");
        };
        d.draft.set(
            entry("colors.scheme").expect("entry"),
            SettingValue::Str("gruvbox-dark".into()),
        );
        app.preview_settings();
        let new = edited(app.settings.get());
        app.reload_file(new.clone());
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(
            app.settings.get().colors.name(),
            "gruvbox-dark",
            "still previewed"
        );
        assert_eq!(
            app.settings.tab_style(),
            jetty_config::TabStyle::Scroll,
            "the file's"
        );
        assert_eq!(
            set_prefs(&app.take_sent()),
            [ClientMsg::SetPrefs(crate::workspaces::prefs_of(&new))],
            "the file's prefs, once"
        );
        assert!(app.dialog.is_open(), "the dialog stays open");
    }

    /// The window focus reports in `sent`.
    fn window_reports(sent: &[ClientMsg]) -> Vec<ClientMsg> {
        sent.iter()
            .filter(|m| matches!(m, ClientMsg::WindowFocused { .. }))
            .cloned()
            .collect()
    }

    #[test]
    fn a_hidden_window_reports_its_own_focus_out() {
        let mut app = showing_two_terminals();
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(
            window_reports(&app.take_sent()),
            [ClientMsg::WindowFocused { focused: true }]
        );
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(window_reports(&app.take_sent()), [], "once when shown");
        // The window loses focus while hidden: only `logic` runs.
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(
            window_reports(&app.take_sent()),
            [ClientMsg::WindowFocused { focused: false }]
        );
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(window_reports(&app.take_sent()), [], "once when hidden");
    }

    #[test]
    fn a_hidden_window_stops_marking_its_terminals_seen() {
        use jetty_protocol::{StatusView, TerminalView};
        let status = |app: &mut ClientApp, s: StatusView| {
            let mut v = TerminalView::default();
            v.id = TerminalId::from(1);
            v.status = s;
            app.mirror.insert_status(v);
        };
        let marks = |sent: Vec<ClientMsg>| -> Vec<ClientMsg> {
            sent.into_iter()
                .filter(|m| matches!(m, ClientMsg::MarkSeen { .. }))
                .collect()
        };
        let mut app = showing_two_terminals();
        status(&mut app, StatusView::Done);
        app.frame(FrameIn::idle().focused(true));
        assert_eq!(
            marks(app.take_sent()),
            [ClientMsg::MarkSeen {
                term: TerminalId::from(1)
            }],
            "seen while focused"
        );
        // The window loses focus while hidden, then the terminal fails.
        app.frame(FrameIn::idle().focused(false).hidden());
        status(&mut app, StatusView::Failed);
        app.frame(FrameIn::idle().focused(false).hidden());
        assert_eq!(marks(app.take_sent()), [], "not seen while unfocused");
    }

    #[test]
    fn open_overview_reply_queues_a_launch() {
        let target = WindowTarget::Overview {
            request: OverviewRequest::ConfirmQuitAll,
        };
        assert_eq!(
            summons(ServerMsg::OpenOverview {
                request: OverviewRequest::ConfirmQuitAll
            }),
            Some(Summons::Launch(target.clone()))
        );
        // The launch queue runs it like any window, with a token.
        let mut app = ClientApp::for_test();
        app.queue_launch(target.clone());
        let launched = app.windows.next_launch_for_test(Some("tok".into()));
        assert_eq!(
            launched.map(|l| (l.target, l.activation_token.map(|t| t.as_str().to_owned()))),
            Some((target, Some("tok".into())))
        );
    }

    /// What the scripted window session was asked, and what it hands out. It keeps the `Activator` contract: a
    /// new request replaces the one in flight, whose answer never comes and whose untaken token is dropped.
    #[derive(Default)]
    struct Script {
        /// The token requested and not yet answered (one at most).
        in_flight: Vec<String>,
        /// The answered token, until `poll_token` takes it or a new request drops it.
        answered: VecDeque<String>,
        /// How many tokens were requested.
        requests: u32,
        /// The tokens `activate` was called with (it fails unless `activation_ok`).
        activations: Vec<String>,
        /// Whether `activate` succeeds.
        activation_ok: bool,
    }

    impl Script {
        /// The compositor answers every request in flight.
        fn answer(&mut self) {
            self.answered.extend(self.in_flight.drain(..));
        }
    }

    /// A window session whose token source makes a token per request (answered when the test says) and whose
    /// activator fails every activation; with `tokens` or `activation` false it offers no token source or no
    /// activator.
    struct ScriptedSession {
        script: Rc<RefCell<Script>>,
        tokens: bool,
        activation: bool,
        keys: jetty_platform::NoKeyTap,
    }

    impl ScriptedSession {
        /// Both capabilities, or neither.
        fn boxed(script: &Rc<RefCell<Script>>, activation: bool) -> Box<dyn WindowSession> {
            Self::with(script, activation, activation)
        }

        fn with(
            script: &Rc<RefCell<Script>>,
            tokens: bool,
            activation: bool,
        ) -> Box<dyn WindowSession> {
            Box::new(Self {
                script: Rc::clone(script),
                tokens,
                activation,
                keys: jetty_platform::NoKeyTap,
            })
        }
    }

    impl WindowSession for ScriptedSession {
        fn pump(&mut self, _window: &dyn HasDisplayHandle) {}

        fn keys(&mut self) -> &mut dyn KeyTap {
            &mut self.keys
        }

        fn tokens(&mut self) -> Option<&mut dyn TokenSource> {
            if self.tokens { Some(self) } else { None }
        }

        fn activator(&mut self) -> Option<&mut dyn Activator> {
            if self.activation { Some(self) } else { None }
        }

        fn close(self: Box<Self>, _window: &dyn HasDisplayHandle) {}
    }

    impl TokenSource for ScriptedSession {
        fn request_token(&mut self, _window: &dyn HasDisplayHandle) {
            let mut s = self.script.borrow_mut();
            // The replaced request: its answer never comes, and its token not yet taken is dropped. RaiseUi
            // polls before every ask, so `answered` is already empty here in these tests: the contract, not a
            // path they reach.
            s.in_flight.clear();
            s.answered.clear();
            s.requests += 1;
            let token = format!("tok-{}", s.requests);
            s.in_flight.push(token);
        }

        fn poll_token(&mut self, _window: &dyn HasDisplayHandle) -> Option<ActivationToken> {
            let token = self.script.borrow_mut().answered.pop_front()?;
            ActivationToken::new(&token)
        }
    }

    impl Activator for ScriptedSession {
        fn activate(
            &mut self,
            _window: &dyn HasDisplayHandle,
            token: &ActivationToken,
        ) -> Result<(), jetty_platform::PlatformError> {
            let mut script = self.script.borrow_mut();
            script.activations.push(token.as_str().to_owned());
            if script.activation_ok {
                return Ok(());
            }
            Err(jetty_platform::PlatformError::Wayland {
                context: "activate",
                message: "scripted failure".to_owned(),
            })
        }
    }

    #[test]
    fn a_scripted_activator_serves_a_reveal() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::boxed(&script, true)),
            ..RaiseUi::default()
        };

        // A reveal waits for the token asked for at the click, and carries it.
        assert_eq!(raise.start_reveal(t(3)), NONE);
        assert_eq!(raise.reveal_step(&window, t0), None, "asked, not answered");
        assert_eq!(script.borrow().requests, 1);
        assert_eq!(raise.reveal_step(&window, t0 + ms(10)), None, "asks once");
        assert_eq!(script.borrow().requests, 1);
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, t0 + ms(20)),
            Some(reveal(t(3), Some("tok-1")))
        );

        // Adversarial: activation fails, so the window asks for attention.
        raise.raise = Some(PendingRaise {
            token: Some("from-server".into()),
        });
        assert_eq!(raise.raise_now(&window, t0, false), Some(ATTENTION));
        assert_eq!(script.borrow().activations, ["from-server"]);
        assert_eq!(
            raise.raise_now(&window, t0, false),
            None,
            "carried out once"
        );

        // Adversarial: the token arrives after TOKEN_WAIT. The reveal has gone without one; the late token is
        // taken and dropped, and the next reveal waits for its own.
        assert_eq!(raise.start_reveal(t(4)), NONE);
        assert_eq!(raise.reveal_step(&window, t0), None);
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT),
            Some(reveal(t(4), None))
        );
        script.borrow_mut().answer();
        assert_eq!(raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(5)), None);
        assert!(
            script.borrow().answered.is_empty(),
            "the late token is taken"
        );
        assert_eq!(raise.start_reveal(t(5)), NONE);
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(10)),
            None,
            "the late token does not serve it"
        );
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT + ms(20)),
            Some(reveal(t(5), Some("tok-3")))
        );

        // Adversarial: the reveal goes without its token and the next reveal asks in the same frame. Its request
        // replaces the abandoned one, whose answer then never comes: the new reveal takes only its own.
        let ta = t0 + TOKEN_WAIT + ms(30);
        assert_eq!(raise.start_reveal(t(6)), NONE);
        assert_eq!(raise.reveal_step(&window, ta), None);
        assert_eq!(script.borrow().requests, 4);
        assert_eq!(
            raise.reveal_step(&window, ta + TOKEN_WAIT),
            Some(reveal(t(6), None))
        );
        assert_eq!(raise.start_reveal(t(7)), NONE);
        assert_eq!(raise.reveal_step(&window, ta + TOKEN_WAIT), None);
        assert_eq!(script.borrow().requests, 5, "the next reveal asks at once");
        script.borrow_mut().answer();
        assert_eq!(
            raise.reveal_step(&window, ta + TOKEN_WAIT + ms(10)),
            Some(reveal(t(7), Some("tok-5")))
        );

        // A session with neither tokens nor an activator: the toolkit's tokens serve (its answer never comes
        // here, so the reveal goes without after TOKEN_WAIT), and a raise asks for attention.
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::boxed(&script, false)),
            ..RaiseUi::default()
        };
        assert_eq!(raise.start_reveal(t(6)), NONE);
        assert_eq!(raise.reveal_step(&window, t0), None);
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT),
            Some(reveal(t(6), None))
        );
        raise.raise = Some(PendingRaise {
            token: Some("tok".into()),
        });
        assert_eq!(raise.raise_now(&window, t0, false), Some(ATTENTION));
        assert_eq!(
            script.borrow().requests,
            5,
            "no request without an activator"
        );
        assert_eq!(script.borrow().activations.len(), 1, "no activation either");
    }

    /// A window whose activations succeed, with a `Raise` carrying a valid token pending.
    fn activating_window(script: &Rc<RefCell<Script>>) -> RaiseUi {
        script.borrow_mut().activation_ok = true;
        RaiseUi {
            session: Some(ScriptedSession::boxed(script, true)),
            ..RaiseUi::default()
        }
    }

    fn raise_with_token(raise: &mut RaiseUi) {
        raise.raise = Some(PendingRaise {
            token: Some("from-server".into()),
        });
    }

    const FOCUS: egui::ViewportCommand = egui::ViewportCommand::Focus;

    #[test]
    fn an_activated_raise_sends_no_focus_command() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        let sent = raise.raise_now(&window, t0, false);
        assert_ne!(sent, Some(FOCUS), "no Focus after an activation");
        assert_eq!(sent, None, "an activation sends nothing at once");
        assert_eq!(script.borrow().activations, ["from-server"]);
    }

    #[test]
    fn an_activated_raise_that_gets_focus_asks_for_nothing() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        assert_eq!(raise.focus_step(t0 + ms(50), false), None);
        assert_eq!(raise.focus_step(t0 + ms(100), true), None);
        assert_eq!(raise.focus_step(t0 + ms(600), true), None);
        assert_eq!(
            raise.focus_step(t0 + ms(700), false),
            None,
            "later loss: no wait"
        );
    }

    #[test]
    fn a_window_that_already_has_focus_does_not_wait() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, true), None);
        assert_eq!(raise.focus_step(t0 + Duration::from_secs(1), false), None);
    }

    #[test]
    fn an_activated_raise_without_focus_asks_for_attention_once() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        assert_eq!(raise.focus_due_in(t0), Some(FOCUS_WAIT));
        assert_eq!(raise.focus_step(t0 + ms(499), false), None);
        assert_eq!(raise.focus_step(t0 + ms(500), false), Some(ATTENTION));
        assert_eq!(raise.focus_step(t0 + Duration::from_secs(2), false), None);
        assert_eq!(raise.focus_due_in(t0 + ms(500)), None);
    }

    #[test]
    fn a_newer_raise_replaces_the_focus_wait() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0 + ms(300), false), None);
        assert_eq!(raise.focus_step(t0 + ms(500), false), None);
        assert_eq!(raise.focus_step(t0 + ms(800), false), Some(ATTENTION));
        assert_eq!(raise.focus_step(t0 + ms(900), false), None);
    }

    #[test]
    fn a_newer_raise_that_cannot_activate_ends_the_old_wait() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        raise.raise = Some(PendingRaise { token: None });
        assert_eq!(
            raise.raise_now(&window, t0 + ms(100), false),
            Some(ATTENTION)
        );
        assert_eq!(
            raise.focus_step(t0 + ms(600), false),
            None,
            "one request only"
        );
    }

    #[test]
    fn focus_from_a_click_during_the_wait_ends_it() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        assert_eq!(raise.focus_step(t0 + ms(200), true), None);
        assert_eq!(raise.focus_step(t0 + ms(300), false), None);
        assert_eq!(raise.focus_step(t0 + ms(600), false), None);
    }

    #[test]
    fn a_reset_ends_the_focus_wait() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        raise_with_token(&mut raise);
        assert_eq!(raise.raise_now(&window, t0, false), None);
        raise.reset();
        assert_eq!(raise.focus_step(t0 + Duration::from_secs(1), false), None);
    }

    #[test]
    fn a_session_with_tokens_but_no_activator_asks_for_attention() {
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::with(&script, true, false)),
            ..RaiseUi::default()
        };
        assert!(!raise.can_activate());
        raise.raise = Some(PendingRaise {
            token: Some("tok".into()),
        });
        assert_eq!(raise.raise_now(&window, t0, false), Some(ATTENTION));
        assert!(
            script.borrow().activations.is_empty(),
            "no activator, no activation"
        );
    }

    #[test]
    fn a_session_with_an_activator_but_no_tokens_makes_the_toolkit_ask() {
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::with(&script, false, true)),
            ..RaiseUi::default()
        };
        assert!(raise.can_activate());
        assert_eq!(
            raise.start_reveal(t(6)),
            NONE,
            "waits for the toolkit's token"
        );
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        assert_eq!(raise.reveal_step(&window, t0), None);
        assert_eq!(raise.claim, Some(Claim::Asked(TokenClaim::Reveal)));
        assert_eq!(
            script.borrow().requests,
            0,
            "the session has no token source"
        );
        assert_eq!(
            raise.reveal_step(&window, t0 + TOKEN_WAIT),
            Some(reveal(t(6), None)),
            "the toolkit never answers: it goes without"
        );
    }

    fn ws(n: u64) -> WindowTarget {
        WindowTarget::Workspace(WorkspaceId::from(n))
    }

    /// A window with a scripted activator, a reveal wait and a launch queue, stepped as `logic` and `ui` step
    /// them.
    struct OneRequest {
        window: DisplayHandle<'static>,
        script: Rc<RefCell<Script>>,
        raise: RaiseUi,
        launches: LaunchQueue,
    }

    impl OneRequest {
        fn new() -> Self {
            let script = Rc::new(RefCell::new(Script::default()));
            Self {
                window: DisplayHandle::web(),
                raise: RaiseUi {
                    session: Some(ScriptedSession::boxed(&script, true)),
                    ..RaiseUi::default()
                },
                script,
                launches: LaunchQueue::default(),
            }
        }

        /// One frame of launches: the launch that runs, as `(target, token)`.
        fn launch(&mut self, now: Instant) -> Option<(WindowTarget, Option<String>)> {
            launch_step(&mut self.launches, &mut self.raise, &self.window, now)
                .map(|l| (l.target, l.activation_token.map(|t| t.as_str().to_owned())))
        }

        /// One frame of the reveal wait: the message it sends.
        fn reveal(&mut self, now: Instant) -> Option<ClientMsg> {
            self.raise.reveal_step(&self.window, now)
        }

        fn requests(&self) -> u32 {
            self.script.borrow().requests
        }

        /// The compositor answers every request in flight.
        fn answer(&self) {
            self.script.borrow_mut().answer();
        }

        /// The compositor never answers the requests in flight.
        fn ignore(&self) {
            self.script.borrow_mut().in_flight.clear();
        }
    }

    /// The scripted activator's `n`th token.
    fn tok(n: u32) -> String {
        format!("tok-{n}")
    }

    #[test]
    fn a_launch_and_a_reveal_never_share_a_token() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();

        // A reveal starts and a launch is queued: one token arrives, and it goes to the reveal, even when the
        // launch polls first; then the launch asks.
        assert_eq!(w.raise.start_reveal(t(3)), NONE);
        w.launches.push(ws(1));
        assert_eq!(w.reveal(t0), None, "the reveal asks");
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1, "one request in flight: the launch waits");
        w.answer();
        assert_eq!(w.launch(t0 + ms(10)), None);
        assert_eq!(
            w.requests(),
            1,
            "the launch neither takes the token nor asks"
        );
        assert_eq!(w.reveal(t0 + ms(10)), Some(reveal(t(3), Some("tok-1"))));
        assert_eq!(w.launch(t0 + ms(20)), None);
        assert_eq!(w.requests(), 2, "then the launch asks");

        // The other way round: a reveal started now does not ask while the launch waits, nor take its token; it
        // asks before the next launch.
        assert_eq!(w.raise.start_reveal(t(4)), NONE);
        assert_eq!(w.reveal(t0 + ms(25)), None);
        assert_eq!(w.requests(), 2, "the reveal waits for the launch's request");
        w.launches.push(ws(2));
        w.answer();
        assert_eq!(w.reveal(t0 + ms(30)), None);
        assert_eq!(w.launch(t0 + ms(30)), Some((ws(1), Some(tok(2)))));
        assert_eq!(w.requests(), 2, "the reveal asks before the next launch");
        assert_eq!(w.reveal(t0 + ms(35)), None);
        assert_eq!(w.launch(t0 + ms(35)), None);
        assert_eq!(w.requests(), 3);
        w.answer();
        assert_eq!(w.launch(t0 + ms(40)), None);
        assert_eq!(w.reveal(t0 + ms(40)), Some(reveal(t(4), Some("tok-3"))));
        assert_eq!(w.launch(t0 + ms(45)), None);
        assert_eq!(w.requests(), 4);
        w.answer();
        assert_eq!(w.launch(t0 + ms(50)), Some((ws(2), Some(tok(4)))));
    }

    #[test]
    fn a_launch_and_a_reveal_never_share_a_late_token() {
        // The reveal's wait ends without its token. The launch asks in the same frame, which replaces the
        // reveal's request: that request's answer never comes, and the launch takes only its own. An answer that
        // comes before the next ask is taken and dropped (`a_server_gone_mid_wait_leaves_its_token_to_no_one`).
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(5)), NONE);
        w.launches.push(ws(3));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), Some(reveal(t(5), None)));
        assert_eq!(w.launch(t0 + TOKEN_WAIT), None);
        assert_eq!(w.requests(), 2, "the launch asks at once");
        w.answer();
        assert_eq!(
            w.launch(t0 + TOKEN_WAIT + ms(10)),
            Some((ws(3), Some(tok(2)))),
            "the launch takes its own token"
        );
        assert!(
            w.script.borrow().answered.is_empty(),
            "the reveal's late token never came"
        );
    }

    #[test]
    fn a_launch_and_a_reveal_both_time_out() {
        // Each asks as soon as the request before it is given up, and goes without its token TOKEN_WAIT after it
        // asked.
        let t0 = Instant::now();
        let just_before = TOKEN_WAIT.saturating_sub(Duration::from_millis(1));
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(6)), NONE);
        w.launches.push(ws(4));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), Some(reveal(t(6), None)));
        let t1 = t0 + TOKEN_WAIT;
        assert_eq!(w.launch(t1), None);
        assert_eq!(w.requests(), 2, "the launch asks at once");
        w.ignore();
        assert_eq!(w.launch(t1 + just_before), None);
        assert_eq!(
            w.launch(t1 + TOKEN_WAIT),
            Some((ws(4), None)),
            "and goes without its token"
        );
        let t2 = t1 + TOKEN_WAIT;
        assert_eq!(w.raise.start_reveal(t(7)), NONE);
        assert_eq!(w.reveal(t2), None);
        assert_eq!(w.requests(), 3, "the reveal asks at once");
        w.ignore();
        assert_eq!(w.reveal(t2 + just_before), None);
        assert_eq!(w.reveal(t2 + TOKEN_WAIT), Some(reveal(t(7), None)));
    }

    #[test]
    fn a_reveal_behind_a_timed_out_launch_asks_at_once() {
        // A reveal started while a launch waits for its token asks in the frame the launch goes without, not
        // TOKEN_WAIT later: its request replaces the launch's, whose answer then never comes.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        w.launches.push(ws(7));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.raise.start_reveal(t(9)), NONE);
        assert_eq!(w.reveal(t0 + ms(10)), None);
        assert_eq!(w.requests(), 1, "the reveal waits for the launch's request");
        assert_eq!(w.launch(t0 + TOKEN_WAIT), Some((ws(7), None)));
        assert_eq!(w.reveal(t0 + TOKEN_WAIT), None);
        assert_eq!(
            w.requests(),
            2,
            "the reveal asks as soon as the launch gives up"
        );
        w.answer();
        assert_eq!(
            w.reveal(t0 + TOKEN_WAIT + ms(10)),
            Some(reveal(t(9), Some("tok-2")))
        );
    }

    #[test]
    fn a_launch_and_a_reveal_waiting_when_the_window_closes() {
        // The window closes mid-wait: its session goes (`close_session_if_closing`) and `on_exit` opens every
        // queued launch, token or not; a reveal still waiting to ask goes without one.
        let t0 = Instant::now();
        let mut w = OneRequest::new();
        w.launches.push(ws(5));
        w.launches.push(ws(6));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        assert_eq!(w.raise.start_reveal(t(8)), NONE);
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.requests(), 1, "the reveal waits for the launch's request");
        w.raise.session = None;
        // What the app does as the session closes (`close_session_if_closing`).
        w.raise.claim = None;
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&opened);
        let open: OpenWindow = Arc::new(move |l: WindowLaunch| {
            seen.lock()
                .expect("lock")
                .push((l.target, l.activation_token.map(|t| t.as_str().to_owned())));
            Ok(())
        });
        flush_launches(&open, &mut w.launches);
        assert_eq!(
            *opened.lock().expect("lock"),
            vec![(ws(5), None), (ws(6), None)]
        );
        let t1 = t0 + Duration::from_millis(1);
        assert_eq!(w.reveal(t1), None);
        assert_eq!(w.reveal(t1 + TOKEN_WAIT), Some(reveal(t(8), None)));
        assert_eq!(
            w.requests(),
            1,
            "the toolkit's request is not the session's"
        );
    }

    #[test]
    fn a_server_gone_mid_wait_leaves_its_token_to_no_one() {
        // The server goes while the launch waits: the queue and the reveal are reset, and the answer to the old
        // request serves no later one. An answer that comes before the next ask is taken and dropped; the next
        // launch asks at once.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        w.launches.push(ws(9));
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        let t1 = t0 + ms(10);
        w.launches = LaunchQueue::default();
        w.raise.reset();
        w.launches.push(ws(10));
        w.answer();
        assert_eq!(w.launch(t1), None, "the old answer is not the launch's");
        assert!(
            w.script.borrow().answered.is_empty(),
            "it is taken and dropped"
        );
        assert_eq!(w.requests(), 2, "and the launch asks at once");
        w.answer();
        assert_eq!(w.launch(t1 + ms(10)), Some((ws(10), Some(tok(2)))));

        // No answer before the next ask: the launch asks at once, which replaces the old request; its answer
        // never comes.
        let t2 = t1 + ms(1000);
        w.launches.push(ws(11));
        assert_eq!(w.launch(t2), None);
        assert_eq!(w.requests(), 3);
        w.launches = LaunchQueue::default();
        w.raise.reset();
        w.launches.push(ws(12));
        assert_eq!(w.launch(t2 + ms(10)), None);
        assert_eq!(w.requests(), 4, "the launch asks at once");
        w.answer();
        assert_eq!(w.launch(t2 + ms(20)), Some((ws(12), Some(tok(4)))));
    }

    #[test]
    fn a_replacing_reveal_asks_again_and_a_queued_launch_does_not() {
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        assert_eq!(w.raise.start_reveal(t(3)), NONE);
        w.launches.push(ws(1));
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.launch(t0), None);
        assert_eq!(w.requests(), 1);
        // A second Open replaces the pending reveal, which goes without its token.
        assert_eq!(w.raise.start_reveal(t(4)), vec![reveal(t(3), None)]);
        assert_eq!(w.reveal(t0 + ms(10)), None);
        assert_eq!(w.requests(), 2, "the replacing reveal asks again");
        assert_eq!(w.launch(t0 + ms(10)), None);
        assert_eq!(w.requests(), 2, "the launch still does not ask");
        // The second request replaced the first, whose answer never comes: the reveal takes the second's token,
        // and the launch then asks for its own.
        w.answer();
        assert_eq!(w.reveal(t0 + ms(20)), Some(reveal(t(4), Some("tok-2"))));
        assert_eq!(w.launch(t0 + ms(20)), None);
        assert_eq!(w.requests(), 3);
        w.answer();
        assert_eq!(w.launch(t0 + ms(30)), Some((ws(1), Some(tok(3)))));
    }

    #[test]
    fn a_claim_raise_activates_with_its_own_token_and_sends_no_focus() {
        // State: a window whose session has a token source and an activator that succeeds (`activating_window`,
        // as `an_activated_raise_sends_no_focus_command` builds it).
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        assert_eq!(raise.start_self_raise(), None, "waits for its token");
        assert_eq!(raise.self_raise_step(&window, t0, false), None);
        assert_eq!(script.borrow().requests, 1, "asked of its own token source");
        assert_eq!(raise.self_raise_step(&window, t0 + ms(10), false), None);
        assert_eq!(script.borrow().requests, 1, "asks once");
        script.borrow_mut().answer();
        let sent = raise.self_raise_step(&window, t0 + ms(20), false);
        assert_ne!(sent, Some(FOCUS), "no Focus");
        assert_eq!(sent, None, "an activation sends nothing at once");
        assert_eq!(script.borrow().activations, ["tok-1"]);
        // The focus wait follows, as after a `Raise`.
        assert_eq!(raise.focus_due_in(t0 + ms(20)), Some(FOCUS_WAIT));
        assert_eq!(
            raise.focus_step(t0 + ms(20) + FOCUS_WAIT, false),
            Some(ATTENTION)
        );
        assert_eq!(
            raise.self_raise_step(&window, t0 + ms(600), false),
            None,
            "once"
        );
    }

    #[test]
    fn a_claim_raise_with_no_token_in_time_asks_for_attention() {
        // State: as `a_claim_raise_activates_with_its_own_token_and_sends_no_focus`; the token never comes.
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = activating_window(&script);
        assert_eq!(raise.start_self_raise(), None);
        assert_eq!(raise.self_raise_step(&window, t0, false), None);
        assert_eq!(script.borrow().requests, 1);
        let just_before = TOKEN_WAIT.saturating_sub(Duration::from_millis(1));
        assert_eq!(
            raise.self_raise_step(&window, t0 + just_before, false),
            None
        );
        assert_eq!(
            raise.self_raise_step(&window, t0 + TOKEN_WAIT, false),
            Some(ATTENTION)
        );
        assert!(
            script.borrow().activations.is_empty(),
            "no token, no activation"
        );
        assert_eq!(raise.focus_due_in(t0 + TOKEN_WAIT), None, "no focus wait");
        // Adversarial: the token arrives late; it is dropped and raises nothing.
        script.borrow_mut().answer();
        assert_eq!(
            raise.self_raise_step(&window, t0 + TOKEN_WAIT * 2, false),
            None
        );
        assert!(
            script.borrow().activations.is_empty(),
            "the late token raises nothing"
        );
    }

    #[test]
    fn a_claim_raise_without_an_activator_asks_for_attention_at_once() {
        // State: a session with a token source and no activator (`a_session_with_tokens_but_no_activator_asks_for_
        // attention`), and a window with no session.
        let window = DisplayHandle::web();
        let t0 = Instant::now();
        let script = Rc::new(RefCell::new(Script::default()));
        let mut raise = RaiseUi {
            session: Some(ScriptedSession::with(&script, true, false)),
            ..RaiseUi::default()
        };
        assert_eq!(raise.start_self_raise(), Some(ATTENTION));
        assert_eq!(raise.self_raise_step(&window, t0, false), None);
        assert_eq!(script.borrow().requests, 0, "no token is asked for");
        let mut raise = RaiseUi::default();
        assert_eq!(raise.start_self_raise(), Some(ATTENTION));
        assert_eq!(raise.self_raise_step(&window, t0, false), None);
        assert_eq!(raise.claim, None, "the toolkit is not asked either");
    }

    #[test]
    fn a_claim_raise_and_a_reveal_never_share_a_token() {
        // State: `OneRequest` (`a_launch_and_a_reveal_never_share_a_token`), its activations succeeding.
        let t0 = Instant::now();
        let ms = Duration::from_millis;
        let mut w = OneRequest::new();
        w.script.borrow_mut().activation_ok = true;
        let claim = |w: &mut OneRequest, now| w.raise.self_raise_step(&w.window, now, false);

        // A reveal asks first; the claim's raise waits for that request, and does not take its token.
        assert_eq!(w.raise.start_reveal(t(3)), NONE);
        assert_eq!(w.reveal(t0), None);
        assert_eq!(w.raise.start_self_raise(), None);
        assert_eq!(claim(&mut w, t0), None);
        assert_eq!(w.requests(), 1, "one request in flight: the raise waits");
        w.answer();
        assert_eq!(claim(&mut w, t0 + ms(10)), None);
        assert!(
            w.script.borrow().activations.is_empty(),
            "not the reveal's token"
        );
        assert_eq!(w.requests(), 1, "nor asks while it is out");
        assert_eq!(w.reveal(t0 + ms(10)), Some(reveal(t(3), Some("tok-1"))));
        assert_eq!(claim(&mut w, t0 + ms(20)), None);
        assert_eq!(w.requests(), 2, "then the raise asks");
        w.answer();
        assert_eq!(claim(&mut w, t0 + ms(30)), None);
        assert_eq!(w.script.borrow().activations, [tok(2)]);

        // The other way round: the raise asks first; a reveal started now waits, and neither takes the other's.
        let t1 = t0 + ms(100);
        assert_eq!(w.raise.start_self_raise(), None);
        assert_eq!(claim(&mut w, t1), None);
        assert_eq!(w.requests(), 3);
        assert_eq!(w.raise.start_reveal(t(4)), NONE);
        assert_eq!(w.reveal(t1), None);
        assert_eq!(w.requests(), 3, "the reveal waits for the raise's request");
        w.answer();
        assert_eq!(w.reveal(t1 + ms(10)), None, "not the raise's token");
        assert_eq!(claim(&mut w, t1 + ms(10)), None);
        assert_eq!(w.script.borrow().activations, [tok(2), tok(3)]);
        assert_eq!(w.reveal(t1 + ms(20)), None);
        assert_eq!(w.requests(), 4, "then the reveal asks");
        w.answer();
        assert_eq!(w.reveal(t1 + ms(30)), Some(reveal(t(4), Some("tok-4"))));
        assert_eq!(
            w.script.borrow().activations.len(),
            2,
            "the raise took one token"
        );

        // A queued launch waits for the raise's request, and the raise's late token serves neither.
        let t2 = t1 + ms(100);
        assert_eq!(w.raise.start_self_raise(), None);
        w.launches.push(ws(1));
        assert_eq!(w.launch(t2), None);
        assert_eq!(w.requests(), 4, "the raise asks before the launch");
        assert_eq!(claim(&mut w, t2), None);
        assert_eq!(w.requests(), 5);
        assert_eq!(
            claim(&mut w, t2 + TOKEN_WAIT),
            Some(ATTENTION),
            "no token in time"
        );
        assert_eq!(w.launch(t2 + TOKEN_WAIT), None);
        assert_eq!(w.requests(), 6, "the launch asks at once");
        w.answer();
        assert_eq!(
            w.launch(t2 + TOKEN_WAIT + ms(10)),
            Some((ws(1), Some(tok(6)))),
            "the launch takes its own token"
        );
        assert_eq!(w.script.borrow().activations.len(), 2);
    }

    #[test]
    fn claiming_a_dropped_tab_raises_with_a_token_and_sends_no_focus() {
        // State: a ready test app (`ClientApp::for_test`) given the scripted session at its first frame, as
        // `pump_window_session` would give it the platform's, with another window's drop offered.
        use egui::{Event, pos2};
        let script = Rc::new(RefCell::new(Script::default()));
        script.borrow_mut().activation_ok = true;
        let mut app = ClientApp::for_test();
        app.raise.tried = true;
        app.raise.session = Some(ScriptedSession::boxed(&script, true));
        // The window has no focus: the window the tab came from has it.
        app.frame(FrameIn::new(vec![Event::PointerGone]).focused(false));
        app.take_sent();
        let commands = |out: &egui::FullOutput| {
            out.viewport_output[&egui::ViewportId::ROOT]
                .commands
                .clone()
        };
        let tab = jetty_protocol::TabId::from(5);
        app.tab_drop_offered(tab);
        let out =
            app.frame(FrameIn::new(vec![Event::PointerMoved(pos2(100.0, 100.0))]).focused(false));
        assert!(
            app.take_sent()
                .contains(&ClientMsg::ClaimDroppedTab { tab, index: None }),
            "the tab is claimed"
        );
        assert!(!commands(&out).contains(&FOCUS), "{:?}", commands(&out));
        assert_eq!(
            script.borrow().requests,
            1,
            "the claiming window asks for its token"
        );
        script.borrow_mut().answer();
        let out = app.frame(FrameIn::idle().focused(false));
        assert!(!commands(&out).contains(&FOCUS), "{:?}", commands(&out));
        assert_eq!(script.borrow().activations, ["tok-1"]);
    }

    #[test]
    fn the_caps_jetty_ui_alone_can_see_are_the_protocols() {
        // jetty-config cannot depend on the protocol or on core, so it repeats a number;
        // this test, which sees both, ties the copies together.
        assert_eq!(
            jetty_config::MAX_PROFILE_AGENT,
            jetty_protocol::MAX_AGENT_ID
        );
    }

    #[test]
    fn giving_up_forgets_the_toolkits_lost_request() {
        let window = DisplayHandle::web();
        let mut raise = RaiseUi::default();
        raise.ask(TokenClaim::Reveal, &window);
        raise.give_up(TokenClaim::Reveal);
        raise.ask(TokenClaim::Reveal, &window);
        raise.toolkit.answered("tok");
        assert_eq!(
            raise
                .take_token(TokenClaim::Reveal, &window)
                .map(|t| t.as_str().to_owned()),
            Some("tok".to_owned())
        );
    }
}
