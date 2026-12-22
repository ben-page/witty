//! Capped wire types: text and lists that cannot hold more than their cap (#199).
//!
//! A server-to-client field that holds text or a list is one of these, so the server cannot build a value a client
//! would refuse, and a client refuses an over-cap value while it decodes, before it allocates past the cap. Each
//! type encodes exactly as the `String` or `Vec<T>` it holds, so no wire byte moves.
//!
//! | Type | Cap and unit | Built with |
//! |---|---|---|
//! | [`WireChars<MAX>`] ([`WireName`] is `WireChars<MAX_TITLE>`) | `MAX` characters | `cut` for display text, `try_new` for a name used as a key |
//! | [`WireText<MAX>`] | `MAX` bytes | `cut` for display text (on a character boundary), `try_new` for text meant literally |
//! | [`WireVersion`] | [`MAX_VERSION`](crate::MAX_VERSION) bytes | `cut`, or `.into()` from a literal |
//! | [`WirePath`] | [`MAX_ARG`] bytes | `new`, `None` over the cap: a cut path names another folder |
//! | [`WireVec<T, MAX>`] | `MAX` elements | `cut` (the first `MAX`) or `try_new` |
//! | [`WireToken`] | 1 to [`MAX_ACTIVATION_TOKEN`](crate::MAX_ACTIVATION_TOKEN) bytes of UTF-8, no whitespace, control or format character | `try_new` |
//!
//! A version literal in the source converts with `.into()` into a [`WireVersion`] (cut, as `cut`; the frozen
//! handshake's test builds its messages so), and an array of `N <= MAX` elements converts into a `WireVec` (checked
//! when it compiles). Nothing else converts implicitly: a payload a peer means literally is never cut by accident.
//!
//! Decoding: text arrives as the borrowed `&str` postcard hands a visitor, and is measured before it is copied; a list
//! is refused when its claimed length is over the cap, and otherwise counted while it is read, so it stops at the
//! element after the cap and never reserves more than the cap. Every refusal is built by one function, [`refusal`],
//! which also keeps the [`CapError`] for the frame reader ([`take_refusal`]): postcard drops a custom error's
//! message, so the reader could not otherwise tell a refusal from a malformed frame.

use std::cell::Cell;

use serde::de;

use crate::CapError;

mod images;
pub use images::*;
mod list;
#[cfg(test)]
mod tests;
mod text;
mod token;

#[cfg(test)]
pub(crate) use list::RESERVED;
pub use list::WireVec;
pub use text::{WireChars, WireName, WirePath, WireText, WireVersion};
pub use token::WireToken;
pub(crate) use token::token_fault;

thread_local! {
    /// The refusal of the decode running on this thread, if a capped value refused. Decoding is synchronous, so the
    /// reader that clears it before a decode and takes it after sees only that decode's refusal.
    static REFUSED: Cell<Option<CapError>> = const { Cell::new(None) };
}

/// The decode error for a capped value over its cap. Every capped type's `Deserialize` builds its refusal here and
/// nowhere else; it keeps `cap` for [`take_refusal`].
fn refusal<E: de::Error>(cap: CapError) -> E {
    let err = E::custom(&cap);
    REFUSED.set(Some(cap));
    err
}

/// Forgets any refusal kept on this thread; a reader calls it before a decode.
pub(crate) fn clear_refusal() {
    REFUSED.set(None);
}

/// The refusal kept by the last decode on this thread, if a capped value refused; a reader calls it after a decode
/// fails.
pub(crate) fn take_refusal() -> Option<CapError> {
    REFUSED.take()
}

/// The error for `actual` over `limit` in a value of `field`'s kind.
fn too_large(field: &'static str, limit: usize, actual: usize) -> CapError {
    CapError::TooLarge {
        field,
        limit,
        actual,
    }
}
