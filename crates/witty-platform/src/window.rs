//! The window session port (feature `window-session`): what the platform does for one client window beyond what
//! the toolkit does, behind two traits, so the client names no platform type.
//!
//! [`WindowSession`] is the platform's view of the window, pumped once per frame and closed with the window; it is
//! the window's key tap ([`KeyTap`], ADR-0033), and it may offer two capabilities apart: a [`TokenSource`],
//! obtaining tokens that let another window come to the front, and an [`Activator`], raising the window with a
//! token another window obtained (ADR-0021).
//! [`window_session`] makes the one that applies to a window: the Wayland session on Wayland (feature `wayland`),
//! the X11 session on X11 (feature `x11`), none elsewhere (a build without an implementation), where the client asks
//! the toolkit for attention.
//!
//! [`compositing`] says whether a translucent window shows what is behind it (checked once, when the window opens).
//!
//! Every method takes the window's display handle, so an implementation can prove the display it adopted is still
//! live before touching it.

#[cfg(any(test, feature = "conformance"))]
pub(crate) mod conformance;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle};

use crate::{ActivationToken, KeyTap, PlatformError};

/// Obtaining tokens that carry the latest input on this window.
pub trait TokenSource {
    /// Starts a token request for this window. One request is in flight. A new request replaces the one in
    /// flight: the replaced request's answer is never returned, and a token that arrived for it and was not yet
    /// taken is dropped. A request that cannot be sent leaves [`poll_token`](Self::poll_token) `None`. A call with
    /// a `window` on another display than the session adopted does nothing, the request in flight included: the
    /// caller passes the same window every time.
    fn request_token(&mut self, window: &dyn HasDisplayHandle);

    /// The token once it has arrived; `None` while pending. Taking it clears it, so a caller that polls every
    /// frame never hands a late token to a later request.
    fn poll_token(&mut self, window: &dyn HasDisplayHandle) -> Option<ActivationToken>;
}

/// Raising a window with a token.
pub trait Activator {
    /// Activates this window with a token another window obtained.
    ///
    /// # Errors
    /// [`PlatformError`] when `window` is not on the display this session adopted (an implementation checks the
    /// display, not the window), the window is gone or the platform refused the request.
    fn activate(
        &mut self,
        window: &dyn HasDisplayHandle,
        token: &ActivationToken,
    ) -> Result<(), PlatformError>;
}

/// The platform's view of one client window, on the window's thread.
pub trait WindowSession {
    /// Report the drop's position in window points without blocking the
    /// window thread. Drop the sender unanswered if the position is unknown.
    /// Motion events can be suppressed during a drag, so some backends
    /// replace the toolkit position with a fresh query.
    fn drop_position(
        &mut self,
        hover: Option<(f32, f32)>,
        _pixels_per_point: f32,
        reply: std::sync::mpsc::Sender<(f32, f32)>,
    ) {
        if let Some(pos) = hover {
            let _ = reply.send(pos);
        }
    }

    /// Once per frame: takes in what the platform has queued for this window, without blocking.
    fn pump(&mut self, window: &dyn HasDisplayHandle);

    /// The key tap: what the toolkit drops from the keyboard. It touches no platform object, so it takes no
    /// display handle.
    fn keys(&mut self) -> &mut dyn KeyTap;

    /// The window's token source; `None` where the platform makes no tokens (the client then asks the toolkit).
    fn tokens(&mut self) -> Option<&mut dyn TokenSource>;

    /// The window's activator; `None` where the platform offers no activation (the client then asks for
    /// attention).
    fn activator(&mut self) -> Option<&mut dyn Activator>;

    /// Releases the session's platform objects while `window` is still open.
    fn close(self: Box<Self>, window: &dyn HasDisplayHandle);
}

/// The window session that applies to `window`, made on the window's thread: Wayland's (feature `wayland`), else
/// X11's (feature `x11`); `Ok(None)` where none does (a build without an implementation for this platform). The
/// Wayland one blocks for one registry roundtrip; the X11 one for its raise connection's setup and one roundtrip
/// (its key tap connects on a helper thread), and a failed setup still gives a session, which connects later.
///
/// # Errors
/// [`PlatformError`] when the window is the platform's but its session cannot be made: a handle is unavailable,
/// Wayland's roundtrip fails, or on X11 the window handle names no X11 window, the display handle names a negative
/// screen or `DISPLAY` does not parse.
pub fn window_session(
    window: &(impl HasDisplayHandle + HasWindowHandle),
) -> Result<Option<Box<dyn WindowSession>>, PlatformError> {
    #[cfg(feature = "wayland")]
    if let Some(session) = crate::wayland::WaylandSession::new(window)? {
        return Ok(Some(Box::new(session)));
    }
    #[cfg(feature = "x11")]
    if let Some(session) = crate::x11::X11Session::new(window)? {
        return Ok(Some(Box::new(session)));
    }
    #[cfg(not(any(feature = "wayland", feature = "x11")))]
    let _ = window;
    Ok(None)
}

/// Whether a translucent window shows what is behind it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compositing {
    /// A compositor runs: a window with an alpha channel shows what is behind it.
    Composited,
    /// No compositor runs: a window with an alpha channel shows an opaque backdrop.
    NotComposited,
    /// The platform cannot say (no implementation for this display, or an unavailable display handle).
    Unknown,
}

/// Whether the display `window` is on composites. Wayland always does (every Wayland compositor composites); X11
/// does when a client owns the `_NET_WM_CM_S<screen>` selection (EWMH), asked on a connection of our own to
/// `DISPLAY` (feature `x11`); any other display, or X11 without the feature, is [`Compositing::Unknown`].
///
/// Call it once, when the window opens, on the window's thread: on X11 it blocks for the connection's setup and at
/// most two roundtrips, at most `X_DEADLINE` in all.
///
/// # Errors
/// [`PlatformError::X11`] when the display handle names no screen, the connection fails or is not set up within
/// `X_DEADLINE`, a request fails, or the display has no such screen.
pub fn compositing(
    window: &(impl HasDisplayHandle + HasWindowHandle),
) -> Result<Compositing, PlatformError> {
    let Ok(display) = window.display_handle() else {
        return Ok(Compositing::Unknown);
    };
    compositing_of(display.as_raw())
}

/// [`compositing`] for the display `raw` names. Pure but for the X11 query.
// Without the `x11` feature no arm can fail; the signature stays the same across features.
#[cfg_attr(not(feature = "x11"), allow(clippy::unnecessary_wraps))]
fn compositing_of(raw: RawDisplayHandle) -> Result<Compositing, PlatformError> {
    match raw {
        RawDisplayHandle::Wayland(_) => Ok(Compositing::Composited),
        #[cfg(feature = "x11")]
        RawDisplayHandle::Xlib(d) => {
            crate::x11::compositing::composited(crate::x11::screen_index(d.screen)?)
        }
        #[cfg(feature = "x11")]
        RawDisplayHandle::Xcb(d) => {
            crate::x11::compositing::composited(crate::x11::screen_index(d.screen)?)
        }
        _ => Ok(Compositing::Unknown),
    }
}

#[cfg(test)]
mod tests {
    use raw_window_handle::{DisplayHandle, HandleError, WaylandDisplayHandle, WindowHandle};

    use super::*;

    /// A window on a display no implementation serves.
    struct Elsewhere(DisplayHandle<'static>);

    impl HasDisplayHandle for Elsewhere {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(self.0)
        }
    }

    impl HasWindowHandle for Elsewhere {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    #[test]
    fn a_window_no_implementation_serves_has_no_session() {
        for display in [
            DisplayHandle::windows(),
            DisplayHandle::web(),
            DisplayHandle::appkit(),
        ] {
            assert!(
                matches!(window_session(&Elsewhere(display)), Ok(None)),
                "{display:?}"
            );
            assert_eq!(
                compositing(&Elsewhere(display)).ok(),
                Some(Compositing::Unknown),
                "{display:?}"
            );
        }
    }

    #[test]
    fn a_wayland_display_composites() {
        let dangling = std::ptr::NonNull::<u8>::dangling().cast();
        let raw = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(dangling));
        assert_eq!(compositing_of(raw).ok(), Some(Compositing::Composited));
    }
}
