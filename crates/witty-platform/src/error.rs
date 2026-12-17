//! The crate's error type.

use std::io;
use std::path::{Path, PathBuf};

/// Errors from platform operations. Messages carry the offending path.
#[derive(Debug, thiserror::Error)]
pub enum PlatformError {
    /// No home folder: `HOME` is unusable and the user database has none.
    #[error(
        "no home folder: set HOME to an absolute path, or set XDG_STATE_HOME and XDG_CONFIG_HOME to absolute paths"
    )]
    NoHome,
    /// `XDG_RUNTIME_DIR` is not set.
    #[error("XDG_RUNTIME_DIR is not set; refusing to fall back to a shared directory")]
    NoRuntimeDir,
    /// The runtime directory exists but is not private to this user.
    #[error("runtime directory {path} is not private: {reason}")]
    UnsafeRuntimeDir {
        /// The directory.
        path: PathBuf,
        /// Why it was rejected.
        reason: String,
    },
    /// Another server already listens on the socket.
    #[error("server already running ({path})")]
    AlreadyRunning {
        /// The lock or socket path that is in use.
        path: PathBuf,
    },
    /// Another process holds the state folder's lock: another server uses the folder.
    #[error("another server uses the state folder ({path})")]
    StateInUse {
        /// The lock file that is held.
        path: PathBuf,
    },
    /// The OS random number generator failed.
    #[error("reading random bytes: {0}")]
    Random(#[source] io::Error),
    /// An I/O operation failed.
    #[error("{context} {path}: {source}")]
    Io {
        /// What was being attempted.
        context: &'static str,
        /// The path involved.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
    /// A Wayland request or the Wayland connection failed.
    #[error("wayland {context}: {message}")]
    Wayland {
        /// What was being attempted.
        context: &'static str,
        /// The underlying error, as text (the Wayland crates' error types stay out of this API).
        message: String,
    },
    /// An X11 request or the X11 connection failed.
    #[error("x11 {context}: {message}")]
    X11 {
        /// What was being attempted.
        context: &'static str,
        /// The underlying error, as text (x11rb's error types stay out of this API).
        message: String,
    },
}

impl PlatformError {
    /// A [`PlatformError::Io`] for `path`: the OS implementations' helper (only `src/unix/` exists yet).
    #[cfg_attr(
        not(unix),
        expect(dead_code, reason = "no implementation for this target yet")
    )]
    pub(crate) fn io(context: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            context,
            path: path.to_path_buf(),
            source,
        }
    }
}
