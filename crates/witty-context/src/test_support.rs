//! Helpers shared by the crate's unit tests.

use witty_core::ContextFolder;

/// The folder at `path`, its canonical path not known.
pub(crate) fn given(path: &str) -> ContextFolder {
    ContextFolder::as_given(path.to_owned())
}

/// The folder at `logical`, whose canonical path is `canonical`.
pub(crate) fn resolved(logical: &str, canonical: &str) -> ContextFolder {
    ContextFolder {
        logical: logical.to_owned(),
        canonical: Some(canonical.to_owned()),
    }
}
