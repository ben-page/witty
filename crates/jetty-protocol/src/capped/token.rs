//! The desktop activation token, [`WireToken`].

use std::borrow::Cow;
use std::fmt;
use std::ops::Deref;

use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{refusal, too_large};
use crate::{CapError, MAX_ACTIVATION_TOKEN};

/// Why `token` is not a valid activation token: `None` when it is one. The one rule, for [`WireToken`] and
/// [`crate::valid_activation_token`].
pub(crate) fn token_fault(token: &str) -> Option<CapError> {
    if token.len() > MAX_ACTIVATION_TOKEN {
        Some(too_large(
            "activation token",
            MAX_ACTIVATION_TOKEN,
            token.len(),
        ))
    } else if !jetty_core::valid_activation_token(token) {
        Some(CapError::BadText {
            field: "activation token",
        })
    } else {
        None
    }
}

/// A desktop activation token as it travels in either direction: 1 to [`MAX_ACTIVATION_TOKEN`] bytes of UTF-8 with no
/// whitespace, control or format character (`jetty_core::valid_activation_token`). A token is passed
/// on literally, so another value is refused, never cut; a message with no token carries `None`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct WireToken(String);

impl WireToken {
    /// `token` whole.
    ///
    /// # Errors
    /// [`CapError::TooLarge`] over [`MAX_ACTIVATION_TOKEN`] bytes; [`CapError::BadText`] when it is empty or holds
    /// whitespace, a control or a format character.
    pub fn try_new<'a>(token: impl Into<Cow<'a, str>>) -> Result<Self, CapError> {
        let token = token.into();
        match token_fault(&token) {
            Some(fault) => Err(fault),
            None => Ok(Self(token.into_owned())),
        }
    }

    /// The token.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The token, owned.
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }
}

impl Deref for WireToken {
    type Target = str;

    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for WireToken {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<WireToken> for String {
    fn from(t: WireToken) -> Self {
        t.0
    }
}

impl fmt::Debug for WireToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl PartialEq<str> for WireToken {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for WireToken {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl Serialize for WireToken {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

struct TokenVisitor;

impl Visitor<'_> for TokenVisitor {
    type Value = WireToken;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a desktop activation token")
    }

    fn visit_str<E: de::Error>(self, s: &str) -> Result<WireToken, E> {
        match token_fault(s) {
            Some(fault) => Err(refusal(fault)),
            None => Ok(WireToken(s.to_owned())),
        }
    }

    fn visit_string<E: de::Error>(self, s: String) -> Result<WireToken, E> {
        match token_fault(&s) {
            Some(fault) => Err(refusal(fault)),
            None => Ok(WireToken(s)),
        }
    }
}

impl<'de> Deserialize<'de> for WireToken {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_str(TokenVisitor)
    }
}
