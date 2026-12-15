//! The errors of setting up a connection.

use std::io;

use jetty_platform::PlatformError;

use super::StopError;

/// Errors from setting up a connection.
#[derive(Debug, thiserror::Error)]
pub enum UiError {
    /// No server is listening, even after starting one.
    #[error("could not connect to the Jetty server: {0}")]
    Connect(PlatformError),
    /// Starting the server failed.
    #[error("could not start the Jetty server: {0}")]
    StartServer(io::Error),
    /// The socket's owner is another user.
    #[error("the server socket belongs to another user")]
    UntrustedPeer,
    /// Setting up the connection threads or socket failed.
    #[error("connection setup failed: {0}")]
    Io(io::Error),
    /// Stopping an incompatible server failed.
    #[error("could not stop the old Jetty server: {0}")]
    StopServer(StopError),
}

impl From<io::Error> for UiError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}
