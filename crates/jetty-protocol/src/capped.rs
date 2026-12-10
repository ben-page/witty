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
//! | [`WirePath`] | [`MAX_ARG`] bytes | `new`, `None` over the cap: a cut path names another folder |
//! | [`WireVec<T, MAX>`] | `MAX` elements | `cut` (the first `MAX`) or `try_new` |
//!
//! A text literal in the source converts with `.into()` (cut, as `cut`), and an array of `N <= MAX` elements converts
//! into a `WireVec` (checked when it compiles). Nothing else converts implicitly.
//!
//! Decoding: text arrives as the borrowed `&str` postcard hands a visitor, and is measured before it is copied; a list
//! is refused when its claimed length is over the cap, and otherwise counted while it is read, so it stops at the
//! element after the cap and never reserves more than the cap. Every refusal is built by one function, [`refusal`].

use serde::de;

use crate::CapError;

mod list;
#[cfg(test)]
mod tests;
mod text;

pub use list::WireVec;
pub use text::{WireChars, WireName, WirePath, WireText};

/// The decode error for a capped value over its cap. Every capped type's `Deserialize` builds its refusal here and
/// nowhere else, so a reader that must tell a cap refusal from a malformed frame has one place to look.
fn refusal<E: de::Error>(cap: CapError) -> E {
    E::custom(cap)
}

/// The error for `actual` over `limit` in a value of `field`'s kind.
fn too_large(field: &'static str, limit: usize, actual: usize) -> CapError {
    CapError::TooLarge {
        field,
        limit,
        actual,
    }
}
