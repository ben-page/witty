//! Helpers shared by the crate's unit tests.

use jetty_core::ContextFolder;

/// The folder at `path`, its canonical path not known.
pub(crate) fn given(path: &str) -> ContextFolder {
    ContextFolder::as_given(path.to_owned())
}
