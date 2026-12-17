//! Wayland activation: raise a client window, and hand the right to raise to another window.
//!
//! winit 0.30 on Wayland cannot raise an existing window: `focus_window` does nothing, and
//! `request_activation_token` sends no input serial, so compositors with focus stealing prevention ignore the
//! token. This capability of the [`WaylandSession`], its [`TokenSource`], turns the latest input serial on our
//! surface (learned by the seats, [`super::seat`]) into an `xdg_activation_v1` token for another window to use, and
//! its [`Activator`] uses a token to activate our surface. A compositor without `xdg_activation_v1` leaves the
//! session without either ([`WindowSession::tokens`](crate::WindowSession::tokens) and
//! [`activator`](crate::WindowSession::activator) are `None`).

use raw_window_handle::HasDisplayHandle;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_token_v1::{
    self, XdgActivationTokenV1,
};
use wayland_protocols::xdg::activation::v1::client::xdg_activation_v1::XdgActivationV1;

use super::{State, WaylandSession};
use crate::{ActivationToken, Activator, PlatformError, TokenSource};

/// Without `xdg_activation_v1` (the session hands out no token source then) [`request_token`](Self::request_token)
/// does nothing and [`poll_token`](Self::poll_token) is `None`.
impl TokenSource for WaylandSession {
    /// Starts a token request for our surface with the latest input serial and its seat.
    ///
    /// Without an input serial on our surface the request goes out without one; the compositor then decides
    /// whether the token may raise anything. A request still in flight is replaced: its token object is destroyed
    /// (an answer to it still on the way is dropped, as it is no longer the pending request), and a token that came
    /// for it and was not yet polled is dropped. If the request cannot be sent (the connection is dead),
    /// [`poll_token`](Self::poll_token) stays `None`. Does nothing when `display` is not the adopted display, or
    /// when the compositor offers no `xdg_activation_v1`.
    fn request_token(&mut self, display: &dyn HasDisplayHandle) {
        let Some(_live) = self.proof(display) else {
            return;
        };
        let Some(session) = self.session.as_mut() else {
            return;
        };
        let state = &mut session.state;
        let Some(activation) = state.activation.as_ref() else {
            return;
        };
        if let Some(old) = state.pending.take() {
            old.destroy();
        }
        // The replaced request's answer, if it came and was not polled, is no answer to this one. A safety net:
        // witty-ui polls before every ask, so nothing is left here then; Dispatch also drops a Done for any token
        // object but `pending`. Not tested here (a `State` needs a live Wayland connection).
        state.token = None;
        let token = activation.get_activation_token(&session.qh, ());
        if let Some((serial, seat)) = state.tracker.latest()
            && let Some(seat) = state.seats.iter().find(|s| s.name == seat)
        {
            token.set_serial(serial, &seat.proxy);
        }
        token.set_surface(&state.surface);
        token.commit();
        state.pending = Some(token);
        let _ = session.flush("flush");
    }

    /// The token once the compositor answers; None while pending, and when `display` is not the adopted display
    /// (the token is kept for a call with the right one). A token the compositor sent that breaks the activation
    /// token rule is dropped when it arrives.
    fn poll_token(&mut self, display: &dyn HasDisplayHandle) -> Option<ActivationToken> {
        let _live = self.proof(display)?;
        self.session.as_mut()?.state.token.take()
    }
}

/// Without `xdg_activation_v1` (the session hands out no activator then) [`activate`](Self::activate) fails.
impl Activator for WaylandSession {
    /// Activates our surface with a token another client obtained.
    ///
    /// # Errors
    /// [`PlatformError::Wayland`] when `display` is not the adopted display, the compositor offers no
    /// `xdg_activation_v1`, the surface is gone or the connection failed. The token meets the activation token rule
    /// by its type.
    fn activate(
        &mut self,
        display: &dyn HasDisplayHandle,
        token: &ActivationToken,
    ) -> Result<(), PlatformError> {
        let not_live = || PlatformError::Wayland {
            context: "activate",
            message: "the display handle is not this window's Wayland display".to_owned(),
        };
        let _live = self.proof(display).ok_or_else(not_live)?;
        let session = self.session.as_mut().ok_or_else(not_live)?;
        let state = &session.state;
        let Some(activation) = state.activation.as_ref() else {
            return Err(PlatformError::Wayland {
                context: "activate",
                message: "the compositor offers no xdg_activation_v1".to_owned(),
            });
        };
        if !state.surface.is_alive() {
            return Err(PlatformError::Wayland {
                context: "activate",
                message: "the window's surface is gone".to_owned(),
            });
        }
        activation.activate(token.as_str().to_owned(), &state.surface);
        session.flush("activate")
    }
}

impl Dispatch<XdgActivationV1, ()> for State {
    /// `xdg_activation_v1` has no events.
    fn event(
        _: &mut Self,
        _: &XdgActivationV1,
        _: <XdgActivationV1 as Proxy>::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<XdgActivationTokenV1, ()> for State {
    /// The compositor's answer to [`TokenSource::request_token`]; answers to a replaced request are dropped.
    fn event(
        state: &mut Self,
        token: &XdgActivationTokenV1,
        event: xdg_activation_token_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let xdg_activation_token_v1::Event::Done { token: value } = event else {
            return;
        };
        if state.pending.as_ref() == Some(token) {
            state.pending = None;
            token.destroy();
            // Tokens are checked before any use: one that breaks the rule is dropped, never handed on.
            state.token = ActivationToken::new(&value);
        }
    }
}
