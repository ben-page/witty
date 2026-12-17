//! The crate's error type.

use std::io;

/// Errors that stop [`run`](crate::run).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServerError {
    /// A server thread could not be started.
    #[error("could not start the {what} thread")]
    Thread {
        /// Which thread.
        what: &'static str,
        /// The underlying error.
        #[source]
        source: io::Error,
    },
    /// The router thread panicked with no terminal to blame: everything was
    /// ended, and the model is lost. Also when the router thread's own guard
    /// against an escaped panic panicked (the thread's join failed): then
    /// what was ended is not known, and the unwind dropped the router.
    #[error("the router thread panicked")]
    RouterPanicked,
    /// The router thread panicked with no terminal to blame while a keeper
    /// keeps the terminals: none was ended, every handle was leaked so none
    /// kills its program, and no window was told it closed. The process must
    /// exit at once, non-zero, without telling the keeper anything: the
    /// keeper then restarts the server, which takes the terminals over.
    #[error("the router thread panicked; its terminals are left to the keeper")]
    TerminalsLeftToKeeper,
}
