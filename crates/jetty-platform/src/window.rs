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
//! Every method takes the window's display handle, so an implementation can prove the display it adopted is still
//! live before touching it.

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};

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
/// Wayland one blocks for one registry roundtrip; the X11 one for its connection's setup and one roundtrip.
///
/// # Errors
/// [`PlatformError`] when the window is the platform's but its session cannot be made (a handle is unavailable,
/// the connection fails).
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

#[cfg(test)]
mod tests {
    use raw_window_handle::{DisplayHandle, HandleError, WindowHandle};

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
        }
    }
}
