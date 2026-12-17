//! The tokens the helper makes for clicks the host gave none for: on X11, from the X server's time at the click.

use std::ffi::OsStr;

use witty_tray::{ClickToken, NoClickToken};

/// Whether the session's display is X11: `wayland` (`WAYLAND_DISPLAY`) unset or empty, and `display` (`DISPLAY`)
/// set and not empty. (A Wayland session with `XWayland` sets both; its clicks are Wayland's.)
pub(crate) fn x11_display(wayland: Option<&OsStr>, display: Option<&OsStr>) -> bool {
    wayland.is_none_or(OsStr::is_empty) && display.is_some_and(|d| !d.is_empty())
}

/// The maker for the environment the helper started in: [`X11ClickToken`] on an X11 display, else none.
pub(crate) fn from_env() -> Box<dyn ClickToken> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY");
    let display = std::env::var_os("DISPLAY");
    if x11_display(wayland.as_deref(), display.as_deref()) {
        on_x11()
    } else {
        Box::new(NoClickToken)
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn on_x11() -> Box<dyn ClickToken> {
    Box::new(X11ClickToken)
}

#[cfg(not(all(unix, not(target_os = "macos"))))]
fn on_x11() -> Box<dyn ClickToken> {
    Box::new(NoClickToken)
}

/// Makes a startup-notification token from the X server's time ([`witty_platform::click_token`], on `DISPLAY`).
#[cfg(all(unix, not(target_os = "macos")))]
struct X11ClickToken;

#[cfg(all(unix, not(target_os = "macos")))]
impl ClickToken for X11ClickToken {
    fn mint(&self) -> Option<String> {
        witty_platform::click_token(None, "Witty")
            .inspect_err(|e| tracing::warn!(error = %e, "could not make a token for a click"))
            .ok()
            .map(|t| t.as_str().to_owned())
    }

    /// Only a token with an X server time (`_TIME<t>`, not 0) raises an X11 window.
    fn serves(&self, host: &str) -> bool {
        witty_platform::token_time(host).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(s: &str) -> &OsStr {
        OsStr::new(s)
    }

    #[test]
    fn x11_when_only_display_is_set() {
        assert!(x11_display(None, Some(os(":0"))));
        assert!(x11_display(Some(os("")), Some(os(":0"))));
    }

    #[test]
    fn not_x11_under_wayland_or_with_no_display() {
        assert!(!x11_display(Some(os("wayland-0")), Some(os(":0"))));
        assert!(!x11_display(Some(os("wayland-0")), None));
        assert!(!x11_display(None, None));
        assert!(!x11_display(None, Some(os(""))));
        assert!(!x11_display(Some(os("")), None));
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn on_x11_a_host_token_serves_only_with_an_x_server_time() {
        assert!(X11ClickToken.serves("host123_TIME4567"));
        assert!(!X11ClickToken.serves("kwin-535"));
        assert!(!X11ClickToken.serves("host_TIME0"));
    }
}
