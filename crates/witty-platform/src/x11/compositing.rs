//! Whether the X display composites: whether a client owns the screen's `_NET_WM_CM_S<screen>` selection (EWMH),
//! which a compositing manager takes for as long as it runs. Asked on a connection of our own, bounded by
//! [`X_DEADLINE`], with no window made.

use std::time::Instant;

use x11rb::connection::Connection as _;
use x11rb::protocol::xproto::ConnectionExt as _;

use super::bounded::{self, Target};
use super::{X_DEADLINE, x11_error};
use crate::{Compositing, PlatformError};

/// Whether the display `DISPLAY` names composites on `screen`.
///
/// # Errors
/// [`PlatformError::X11`] when the connection fails or is not set up within `X_DEADLINE`, a request fails, or the
/// display has no such screen.
pub(crate) fn composited(screen: usize) -> Result<Compositing, PlatformError> {
    composited_at(&Target::parse(None)?, screen, Instant::now() + X_DEADLINE)
}

/// [`composited`] on `target`, by `deadline`.
fn composited_at(
    target: &Target,
    screen: usize,
    deadline: Instant,
) -> Result<Compositing, PlatformError> {
    let (conn, _) = bounded::connect(target, deadline)?;
    if screen >= conn.setup().roots.len() {
        return Err(x11_error(
            "screen",
            &format!("the display has no screen {screen}"),
        ));
    }
    let name = format!("_NET_WM_CM_S{screen}");
    let atom = conn
        .intern_atom(true, name.as_bytes())
        .map_err(|e| x11_error("intern atom", &e))?
        .reply()
        .map_err(|e| x11_error("intern atom", &e))?
        .atom;
    // Atom 0 (`None`): no client ever named the selection, so none owns it.
    if atom == 0 {
        return Ok(Compositing::NotComposited);
    }
    let owner = conn
        .get_selection_owner(atom)
        .map_err(|e| x11_error("selection owner", &e))?
        .reply()
        .map_err(|e| x11_error("selection owner", &e))?
        .owner;
    Ok(if owner == 0 {
        Compositing::NotComposited
    } else {
        Compositing::Composited
    })
}

#[cfg(test)]
mod tests {

    use super::super::fake_server::{
        Answer, FakeServer, GET_SELECTION_OWNER, MARGIN, Seen, bounded,
    };
    use super::*;

    const INTERN_ATOM: u8 = 16;

    /// Asks a fake server that answers `InternAtom` with `atom` and `GetSelectionOwner` with `owner` about
    /// `screen` of a display of `screens`; returns the answer and what the server was asked.
    fn ask(
        atom: u32,
        owner: u32,
        screen: usize,
        screens: usize,
    ) -> (Result<Compositing, PlatformError>, Seen) {
        let server = FakeServer::start_with_screens(Answer::Compositing { atom, owner }, screens);
        let target = server.target();
        let (result, _) =
            bounded(move || composited_at(&target, screen, Instant::now() + X_DEADLINE));
        (result, server.join_seen())
    }

    #[test]
    fn an_owned_compositing_selection_composites() {
        let (result, seen) = ask(0x123, 0x0040_0001, 0, 1);
        assert_eq!(result.ok(), Some(Compositing::Composited));
        assert_eq!(seen.names, ["_NET_WM_CM_S0"]);
        assert_eq!(
            seen.only_if_exists,
            [true],
            "a query must not create the atom"
        );
        assert_eq!(
            seen.selections,
            [0x123],
            "owner asked for the interned atom"
        );
    }

    #[test]
    fn an_unowned_selection_does_not_composite() {
        let (result, seen) = ask(0x123, 0, 0, 1);
        assert_eq!(result.ok(), Some(Compositing::NotComposited));
        assert_eq!(seen.opcodes, [INTERN_ATOM, GET_SELECTION_OWNER]);
    }

    #[test]
    fn an_atom_never_named_means_no_compositor() {
        let (result, seen) = ask(0, 0x0040_0001, 0, 1);
        assert_eq!(result.ok(), Some(Compositing::NotComposited));
        assert_eq!(seen.opcodes, [INTERN_ATOM], "nothing after the intern");
        assert!(!seen.opcodes.contains(&GET_SELECTION_OWNER));
    }

    #[test]
    fn the_screen_names_the_selection() {
        let (result, seen) = ask(0x123, 0x0040_0001, 1, 2);
        assert_eq!(result.ok(), Some(Compositing::Composited));
        assert_eq!(seen.names, ["_NET_WM_CM_S1"]);
    }

    #[test]
    fn a_screen_the_display_lacks_is_an_error() {
        let (result, seen) = ask(0x123, 0x0040_0001, 1, 1);
        assert!(result.is_err(), "{result:?}");
        assert!(seen.opcodes.is_empty(), "no request for a missing screen");
    }

    #[test]
    fn a_hung_server_fails_within_the_deadline() {
        let server = FakeServer::start(Answer::SetupOnly);
        let target = server.target();
        let (result, took) =
            bounded(move || composited_at(&target, 0, Instant::now() + X_DEADLINE));
        assert!(
            result.is_err(),
            "an answer from a stalled server: {result:?}"
        );
        assert!(
            took >= X_DEADLINE,
            "gave up after {took:?}, before the deadline"
        );
        assert!(took < X_DEADLINE + MARGIN, "took {took:?}");
        server.join();
    }
}
