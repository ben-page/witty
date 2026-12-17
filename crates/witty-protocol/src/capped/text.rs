//! Capped text: [`WireChars`] (and [`WireName`]), [`WireText`] and [`WirePath`].

use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{refusal, too_large};
use crate::{CapError, MAX_ARG, MAX_TITLE, MAX_VERSION};

/// `s`'s length in characters when that is over `max`; `None` when it fits.
fn chars_over(s: &str, max: usize) -> Option<usize> {
    if s.len() <= max {
        return None;
    }
    let n = s.chars().count();
    (n > max).then_some(n)
}

/// `s` cut to its first `end` bytes (`end` on a character boundary), copying only what is kept.
fn keep(s: Cow<'_, str>, end: usize) -> String {
    match s {
        Cow::Borrowed(b) => b[..end].to_owned(),
        Cow::Owned(mut o) => {
            o.truncate(end);
            o
        }
    }
}

macro_rules! text_common {
    ($name:ident $(<const $max:ident: usize>)?) => {
        impl$(<const $max: usize>)? $name$(<$max>)? {
            /// The text.
            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// The text, owned.
            #[must_use]
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl$(<const $max: usize>)? Deref for $name$(<$max>)? {
            type Target = str;

            fn deref(&self) -> &str {
                &self.0
            }
        }

        impl$(<const $max: usize>)? AsRef<str> for $name$(<$max>)? {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }

        impl$(<const $max: usize>)? From<$name$(<$max>)?> for String {
            fn from(t: $name$(<$max>)?) -> Self {
                t.0
            }
        }

        impl$(<const $max: usize>)? fmt::Debug for $name$(<$max>)? {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Debug::fmt(&self.0, f)
            }
        }

        impl$(<const $max: usize>)? fmt::Display for $name$(<$max>)? {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl$(<const $max: usize>)? PartialEq<str> for $name$(<$max>)? {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }

        impl$(<const $max: usize>)? PartialEq<&str> for $name$(<$max>)? {
            fn eq(&self, other: &&str) -> bool {
                self.0 == *other
            }
        }

        impl$(<const $max: usize>)? PartialEq<String> for $name$(<$max>)? {
            fn eq(&self, other: &String) -> bool {
                self.0 == *other
            }
        }

        impl$(<const $max: usize>)? PartialEq<$name$(<$max>)?> for str {
            fn eq(&self, other: &$name$(<$max>)?) -> bool {
                *self == other.0
            }
        }

        impl$(<const $max: usize>)? PartialEq<$name$(<$max>)?> for &str {
            fn eq(&self, other: &$name$(<$max>)?) -> bool {
                **self == other.0
            }
        }

        impl$(<const $max: usize>)? PartialEq<$name$(<$max>)?> for String {
            fn eq(&self, other: &$name$(<$max>)?) -> bool {
                *self == other.0
            }
        }

        impl$(<const $max: usize>)? Serialize for $name$(<$max>)? {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.0)
            }
        }
    };
}

/// Text of at most `MAX` characters: display text a person reads (cut), or a name used as a key (refused). See
/// [`WireName`] for the display-name cap.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct WireChars<const MAX: usize>(String);

/// A display name (a title, a workspace, repo, branch or profile name): at most [`MAX_TITLE`] characters.
pub type WireName = WireChars<MAX_TITLE>;

impl<const MAX: usize> WireChars<MAX> {
    /// `s` cut to its first `MAX` characters.
    #[must_use]
    pub fn cut<'a>(s: impl Into<Cow<'a, str>>) -> Self {
        let s = s.into();
        match s.char_indices().nth(MAX) {
            Some((end, _)) => Self(keep(s, end)),
            None => Self(s.into_owned()),
        }
    }

    /// `s` whole.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when `s` is over `MAX` characters.
    pub fn try_new<'a>(s: impl Into<Cow<'a, str>>) -> Result<Self, CapError> {
        let s = s.into();
        match chars_over(&s, MAX) {
            Some(n) => Err(too_large("name", MAX, n)),
            None => Ok(Self(s.into_owned())),
        }
    }
}

text_common!(WireChars<const MAX: usize>);

/// Text of at most `MAX` bytes: display text a person reads (cut on a character boundary), or text meant literally
/// (a command, an id, a settings path: refused).
///
/// It is built with `try_new` (or `cut`), never by `.into()`, so nothing cuts a payload by accident (only a
/// [`WireVersion`] converts from a literal):
///
/// ```compile_fail,E0277
/// let paste: witty_protocol::WireText<{ witty_protocol::MAX_PASTE }> = "text".into();
/// ```
///
/// ```compile_fail,E0277
/// // The key text's cap equals the version's (64 bytes): still no conversion.
/// let key: witty_protocol::WireText<{ witty_protocol::MAX_KEY_TEXT }> = "a".into();
/// ```
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct WireText<const MAX: usize>(String);

impl<const MAX: usize> WireText<MAX> {
    /// `s` cut to at most `MAX` bytes, on a character boundary.
    #[must_use]
    pub fn cut<'a>(s: impl Into<Cow<'a, str>>) -> Self {
        let s = s.into();
        if s.len() <= MAX {
            return Self(s.into_owned());
        }
        let end = s.floor_char_boundary(MAX);
        Self(keep(s, end))
    }

    /// `s` whole.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when `s` is over `MAX` bytes.
    pub fn try_new<'a>(s: impl Into<Cow<'a, str>>) -> Result<Self, CapError> {
        let s = s.into();
        if s.len() > MAX {
            return Err(too_large("text", MAX, s.len()));
        }
        Ok(Self(s.into_owned()))
    }
}

text_common!(WireText<const MAX: usize>);

/// A peer's version text (`Hello.client_version`, `Welcome.server_version`, `Incompatible.server_version`): at most
/// [`MAX_VERSION`] bytes, cut on a character boundary (a version is shown, not run). Its own type, so it alone
/// converts from a literal in the source (the frozen handshake's test builds its messages so):
///
/// ```
/// let version: witty_protocol::WireVersion = "1.0.0".into();
/// assert_eq!(version, "1.0.0");
/// ```
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct WireVersion(String);

impl WireVersion {
    /// `s` cut to at most [`MAX_VERSION`] bytes, on a character boundary.
    #[must_use]
    pub fn cut<'a>(s: impl Into<Cow<'a, str>>) -> Self {
        Self(WireText::<MAX_VERSION>::cut(s).0)
    }

    /// `s` whole.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when `s` is over [`MAX_VERSION`] bytes.
    pub fn try_new<'a>(s: impl Into<Cow<'a, str>>) -> Result<Self, CapError> {
        WireText::<MAX_VERSION>::try_new(s).map(|t| Self(t.0))
    }
}

impl From<&'static str> for WireVersion {
    /// A literal in the source, cut as [`cut`](Self::cut).
    fn from(s: &'static str) -> Self {
        Self::cut(s)
    }
}

text_common!(WireVersion);

/// A repo id or folder path of at most [`MAX_ARG`] bytes. Never cut, since a cut path names another folder: a longer
/// one is not carried at all.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct WirePath(String);

impl WirePath {
    /// `s` whole, or `None` when it is over [`MAX_ARG`] bytes.
    #[must_use]
    pub fn new<'a>(s: impl Into<Cow<'a, str>>) -> Option<Self> {
        let s = s.into();
        (s.len() <= MAX_ARG).then(|| Self(s.into_owned()))
    }

    /// `s` whole, for a path a peer means literally (a launch's folder).
    ///
    /// # Errors
    /// [`CapError::TooLarge`] when `s` is over [`MAX_ARG`] bytes.
    pub fn try_new<'a>(s: impl Into<Cow<'a, str>>) -> Result<Self, CapError> {
        let s = s.into();
        if s.len() > MAX_ARG {
            return Err(too_large("path", MAX_ARG, s.len()));
        }
        Ok(Self(s.into_owned()))
    }
}

text_common!(WirePath);

/// Decodes text checked by `check` (`Err` with the refusal when it does not fit) before it is copied: the types ask
/// for a `&str` (`deserialize_str`), which postcard lends from the frame, so an over-cap text is measured, never
/// copied. A format that hands over an owned `String` instead keeps it without a copy.
struct TextVisitor<T> {
    what: &'static str,
    check: fn(&str) -> Result<(), CapError>,
    make: fn(String) -> T,
}

impl<T> Visitor<'_> for TextVisitor<T> {
    type Value = T;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.what)
    }

    fn visit_str<E: de::Error>(self, s: &str) -> Result<T, E> {
        (self.check)(s).map_err(refusal)?;
        Ok((self.make)(s.to_owned()))
    }

    fn visit_string<E: de::Error>(self, s: String) -> Result<T, E> {
        (self.check)(&s).map_err(refusal)?;
        Ok((self.make)(s))
    }
}

impl<'de, const MAX: usize> Deserialize<'de> for WireChars<MAX> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TextVisitor {
            what: "a string of capped characters",
            check: |s| chars_over(s, MAX).map_or(Ok(()), |n| Err(too_large("name", MAX, n))),
            make: Self,
        })
    }
}

impl<'de, const MAX: usize> Deserialize<'de> for WireText<MAX> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TextVisitor {
            what: "a string of capped bytes",
            check: |s| {
                if s.len() > MAX {
                    Err(too_large("text", MAX, s.len()))
                } else {
                    Ok(())
                }
            },
            make: Self,
        })
    }
}

impl<'de> Deserialize<'de> for WireVersion {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TextVisitor {
            what: "a version of capped bytes",
            check: |s| {
                if s.len() > MAX_VERSION {
                    Err(too_large("text", MAX_VERSION, s.len()))
                } else {
                    Ok(())
                }
            },
            make: Self,
        })
    }
}

impl<'de> Deserialize<'de> for WirePath {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TextVisitor {
            what: "a path of capped bytes",
            check: |s| {
                if s.len() > MAX_ARG {
                    Err(too_large("path", MAX_ARG, s.len()))
                } else {
                    Ok(())
                }
            },
            make: Self,
        })
    }
}
