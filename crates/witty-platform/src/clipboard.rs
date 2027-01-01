//! The clipboard of a process that may have no window, or none with the keyboard focus: what an upgrade asks before
//! a window is replaced ([`clipboard_holds`]) and after ([`offer_if_empty`]), ADR-0055. Implemented on Wayland
//! compositors with `ext_data_control_manager_v1` (feature `wayland`); everywhere else neither knows anything, and
//! the caller goes through the toolkit.

/// How long the clipboard's owner has to send its text: a hung program is not waited for.
#[cfg(feature = "wayland")]
const OWNER_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// What came of [`offer_if_empty`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardOffer {
    /// The clipboard was empty and holds the text now. This process serves it until the clipboard is set again.
    Made,
    /// The clipboard holds something: left as it is.
    Taken,
    /// There is no way to tell, or to set it: nothing was done.
    Unsupported,
}

/// Whether the clipboard holds `text` now (line ends apart), whoever put it there; `None` when there is no way to
/// tell. Blocks for a few roundtrips to the compositor and for the text's owner, up to a second: never call it on a
/// window's thread.
#[must_use]
pub fn clipboard_holds(text: &str) -> Option<bool> {
    #[cfg(feature = "wayland")]
    return crate::wayland::clipboard::holds(text, OWNER_WAIT);
    #[cfg(not(feature = "wayland"))]
    {
        let _ = text;
        None
    }
}

/// Puts `text` on the clipboard if it is empty, without a window. Blocks for a few roundtrips to the compositor.
#[must_use]
pub fn offer_if_empty(text: &str) -> ClipboardOffer {
    #[cfg(feature = "wayland")]
    return crate::wayland::clipboard::offer_if_empty(text);
    #[cfg(not(feature = "wayland"))]
    {
        let _ = text;
        ClipboardOffer::Unsupported
    }
}
