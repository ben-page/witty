//! The client half of the handshake, shared by every client (#196): write `Hello`, read the server's `Welcome`, and
//! only then write `Attach` (ADR-0029's order, so a server that cannot serve this client never sees an `Attach`).
//!
//! It works on messages, through two callbacks, so a client's own transport (a socket, or a test's script) drives it.
//! What stays with the caller: checking the server's peer uid before calling, any read timeout (set on its socket
//! before calling), and raising its reader's frame limit to [`MAX_SERVER_FRAME`](crate::MAX_SERVER_FRAME) once this
//! returns `Ok` (the answer is read as a handshake frame).

use std::io;

use crate::{
    AttachTo, ClientEnv, ClientMsg, LaunchSpec, PROTO_VERSION, ServerMsg, WireVersion, accepts,
};

/// What a client says in its handshake: its build, and what its `Attach` asks for.
#[derive(Clone, Debug, PartialEq)]
pub struct ClientHello {
    /// The client's version, shown by the server; cut to [`MAX_VERSION`](crate::MAX_VERSION) bytes on the wire.
    pub client_version: String,
    /// What the window shows.
    pub attach: AttachTo,
    /// What the first tab runs when the attach creates a workspace.
    pub launch: Option<LaunchSpec>,
    /// The client's session variables.
    pub env: ClientEnv,
}

/// The server accepted the handshake.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Welcomed {
    /// The protocol version both sides speak from here on.
    pub proto: u32,
    /// The server's version.
    pub server_version: String,
}

/// Why the handshake failed.
#[derive(Debug, thiserror::Error)]
pub enum HandshakeError {
    /// The server refused this client's protocol version, or welcomed it at a version the client does not speak.
    #[error("the server speaks protocol {server_proto} (version {server_version})")]
    Incompatible {
        /// The server's protocol version.
        server_proto: u32,
        /// The server's version.
        server_version: String,
    },
    /// The server's first message was neither `Welcome` nor `Incompatible`.
    #[error("the server did not start with Welcome")]
    NotWelcome,
    /// The server closed the connection: end of stream, a reset or a broken pipe.
    #[error("the server hung up")]
    HungUp,
    /// Any other failure to write or read, a read timeout included.
    #[error("the handshake failed")]
    Io(#[source] io::Error),
}

/// Runs the client half of the handshake: writes `Hello` (announcing the newest of `supported`) through `send`, reads
/// one message through `recv` (`Ok(None)`: the peer closed), and writes `Attach` only after a `Welcome` at a version in
/// `supported`. A refused client never writes `Attach`.
///
/// A refusal already received outranks a failed write: when the `Hello` write fails because the server hung up, the
/// answer is still read, and an `Incompatible` (or a `Welcome` at a version this client does not speak) is reported as
/// [`HandshakeError::Incompatible`], not as the hang-up.
///
/// # Errors
/// See [`HandshakeError`].
pub fn client_handshake<S, R>(
    mut send: S,
    mut recv: R,
    hello: ClientHello,
    supported: &[u32],
) -> Result<Welcomed, HandshakeError>
where
    S: FnMut(&ClientMsg) -> io::Result<()>,
    R: FnMut() -> io::Result<Option<ServerMsg>>,
{
    let ClientHello {
        client_version,
        attach,
        launch,
        env,
    } = hello;
    // The newest version this client speaks (ADR-0029); a client that speaks none still says which it was built at.
    let proto = supported.iter().copied().max().unwrap_or(PROTO_VERSION);
    let hello = ClientMsg::Hello {
        proto,
        // Display text: cut, never refused.
        client_version: WireVersion::cut(client_version),
    };
    let attach = ClientMsg::Attach {
        to: attach,
        launch,
        env: Box::new(env),
    };
    // A server that refuses may close before `Hello` is all written: the write then fails as a hang-up, but the
    // refusal is already on its way, so it is read before the failed write is reported. Any other write failure is
    // reported at once.
    let written = match send(&hello) {
        Err(e) if !hung_up(&e) => return Err(HandshakeError::Io(e)),
        written => written,
    };
    let first = match recv() {
        Ok(Some(m)) => m,
        Ok(None) => return Err(HandshakeError::HungUp),
        Err(e) => return Err(io_error(written.err().unwrap_or(e))),
    };
    match first {
        ServerMsg::Welcome {
            proto,
            server_version,
        } if accepts(supported, proto) => {
            // Only a refusal outranks a failed write: a server that welcomed half a handshake is still gone.
            written.map_err(io_error)?;
            // `Attach` follows only an accepted `Welcome`: a server that cannot serve this client must never act on it.
            send(&attach).map_err(io_error)?;
            Ok(Welcomed {
                proto,
                server_version: server_version.into_string(),
            })
        }
        ServerMsg::Welcome {
            proto: server_proto,
            server_version,
        }
        | ServerMsg::Incompatible {
            server_proto,
            server_version,
        } => Err(HandshakeError::Incompatible {
            server_proto,
            server_version: server_version.into_string(),
        }),
        ServerMsg::Workspace(_)
        | ServerMsg::TermUpdate(_)
        | ServerMsg::SelectedText { .. }
        | ServerMsg::ClosedSessions(_)
        | ServerMsg::ForegroundBusy { .. }
        | ServerMsg::Notice { .. }
        | ServerMsg::WindowClosed
        | ServerMsg::OpenWindow { .. }
        | ServerMsg::TabDropOffered { .. }
        | ServerMsg::Workspaces(_)
        | ServerMsg::RepoOffer { .. }
        | ServerMsg::Activity { .. }
        | ServerMsg::ActivityOutput { .. }
        | ServerMsg::ConsentRequest(_)
        | ServerMsg::ConsentWithdrawn { .. }
        | ServerMsg::TerminalNotification(_)
        | ServerMsg::Overview(_)
        | ServerMsg::Raise { .. }
        | ServerMsg::OpenOverview { .. }
        | ServerMsg::OverviewRequest(_)
        | ServerMsg::Span { .. }
        | ServerMsg::SearchResult { .. }
        | ServerMsg::NeedsYou { .. }
        | ServerMsg::WittyMode { .. }
        | ServerMsg::SearchMatches { .. }
        | ServerMsg::HandedOff
        | ServerMsg::QuickMatches { .. }
        | ServerMsg::Link { .. }
        | ServerMsg::Synced { .. }
        | ServerMsg::Upgrading
        | ServerMsg::Relaunch { .. }
        | ServerMsg::UpgradeAborted { .. }
        | ServerMsg::Exiting
        | ServerMsg::CloseAsks { .. }
        | ServerMsg::GitEvent { .. }
        | ServerMsg::GitResult { .. }
        | ServerMsg::GitChanged { .. }
        | ServerMsg::Installed { .. }
        | ServerMsg::GitExpired { .. }
        | ServerMsg::LayoutPanels { .. }
        | ServerMsg::HostingResult { .. }
        | ServerMsg::ClipboardQuestion { .. }
        | ServerMsg::ClipboardWrite { .. }
        | ServerMsg::AgentMessages { .. }
        | ServerMsg::Placed { .. } => Err(HandshakeError::NotWelcome),
    }
}

/// An I/O error as a handshake failure: a hang-up is [`HandshakeError::HungUp`], anything else keeps its error.
fn io_error(e: io::Error) -> HandshakeError {
    if hung_up(&e) {
        HandshakeError::HungUp
    } else {
        HandshakeError::Io(e)
    }
}

/// Whether `e` says the server closed the connection: end of stream, a reset, a broken pipe.
fn hung_up(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::UnexpectedEof
            | io::ErrorKind::ConnectionReset
            | io::ErrorKind::ConnectionAborted
            | io::ErrorKind::BrokenPipe
    )
}

#[cfg(test)]
mod tests;
