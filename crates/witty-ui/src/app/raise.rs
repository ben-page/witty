//! Raising windows: this window when the server asks (`Raise`) or when it claims a tab another window dropped (with a
//! token from its own token source), the window showing a terminal or workspace the Overview opens (`Reveal` or
//! `RaiseWorkspace` with an activation token from this window), and reporting this window's focus (`WindowFocused`).
//!
//! On Wayland a window cannot raise itself without a token, and winit's own tokens carry no input serial, so
//! compositors with focus stealing prevention ignore them. The window keeps the platform's [`WindowSession`]
//! ([`witty_platform::window_session`], created at its first frame; the Wayland or the X11 session), whose
//! [`TokenSource`](witty_platform::TokenSource) makes tokens that carry the latest input on this window (Wayland only;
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

use witty_platform::raw_window_handle::HasDisplayHandle;
use witty_platform::{ActivationToken, Activator, KeyTap, WindowSession};
use witty_protocol::{ClientMsg, ServerMsg};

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
    pub(super) pending_drop: Option<super::drops::Pending>,
    /// The window's platform session; `None` until the first frame, where
    /// no implementation applies, or once closed.
    session: Option<Box<dyn WindowSession>>,
    /// Whether creating the session was tried (once per window).
    tried: bool,
    /// The toolkit's tokens, the token source when the session has none.
    pub(super) toolkit: ToolkitTokens,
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
    appearance: Option<witty_platform::DesktopAppearance>,
    sent_theme: Option<witty_platform::DesktopPreference>,
    /// The wait for window focus after an activation.
    focus_wait: FocusWait,
}

impl RaiseUi {
    /// Start the portal monitor only for a configured pair. Called when
    /// profiles change, never as a per-frame walk of the profile list.
    pub(super) fn follow_theme(&mut self, ctx: &egui::Context, settings: &witty_config::Settings) {
        if settings.profiles.iter().any(|p| p.schemes.is_some()) {
            self.appearance.get_or_insert_with(|| {
                let ctx = ctx.clone();
                witty_platform::DesktopAppearance::watch(move || ctx.request_repaint())
            });
        } else {
            self.appearance = None;
        }
        self.sent_theme = None;
    }

    pub(super) fn take_pending_drop(&mut self) -> Option<super::drops::Pending> {
        self.pending_drop.take()
    }

    pub(super) fn set_pending_drop(&mut self, pending: Option<super::drops::Pending>) {
        self.pending_drop = pending;
    }

    /// Ask about this drop only. A failed platform session cannot use
    /// stale toolkit coordinates.
    pub(super) fn drop_position(
        &mut self,
        ctx: &egui::Context,
    ) -> std::sync::mpsc::Receiver<(f32, f32)> {
        let hover = ctx.input(|i| i.pointer.hover_pos()).map(|p| (p.x, p.y));
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(session) = self.session.as_mut() {
            session.drop_position(hover, ctx.pixels_per_point(), tx);
        } else if let Some(pos) = hover
            && (!self.tried
                || ctx.input(|i| {
                    i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::PointerMoved(_)))
                }))
        {
            let _ = tx.send(pos);
        }
        rx
    }

    /// Forgets what belongs to a server that is gone (its terminal ids and
    /// raises); the next connection gets this window's focus again. The claim
    /// ends: a token asked for or arrived is no one's now, and an answer to it
    /// reaches no one (see [`Claim`]).
    pub(super) fn reset(&mut self) {
        self.pending_drop = None;
        self.raise = None;
        self.reveal = RevealWait::default();
        self.self_raise = SelfRaiseWait::default();
        self.claim = None;
        self.toolkit.forget();
        self.sent_theme = None;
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
            // The protocol's token rule and the platform's are one rule, `witty_core::valid_activation_token`, so a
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
            self.raise.session = witty_platform::window_session(frame)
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
        if !focused || !ready || self.mirror.workspace().is_none() {
            self.raise.sent_theme = None;
        } else if let Some(watch) = &self.raise.appearance
            && let Some(preference) = watch.sample()
            && self.raise.sent_theme != Some(preference)
        {
            self.send(ClientMsg::DesktopTheme {
                light: preference.light,
            });
            self.raise.sent_theme = Some(preference);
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
mod tests;
