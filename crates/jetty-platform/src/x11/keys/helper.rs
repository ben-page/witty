//! The X11 key tap's helper thread, `jetty-x11-keys`: the only code of the tap that sends a request or waits on the
//! X server. Its job connects the tap ([`connect`]) or reads the keymap again ([`read`]), and every wait ends by the
//! job's deadline ([`BoundedStream`]). The window thread never joins it: the outcome comes back on a channel, and a
//! tap dropped meanwhile leaves the thread to end by that deadline.

use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::Receiver;
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{
    self, ConnectionExt as _, EventType, NKNDetail, NameDetail, PerClientFlag, SelectEventsAux,
    SelectEventsAuxNewKeyboardNotify, SelectEventsAuxStateNotify, StatePart,
};
use x11rb::protocol::xproto::{
    Atom, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window,
};
use x11rb::rust_connection::RustConnection;

use super::plan::Job;
use crate::PlatformError;
use crate::x11::bounded::{self, BoundedStream, Target};
use crate::x11::keymap::{VIRTUAL_MOD_NAMES, XkbMap, map_parts, mask_bits, virtual_mod_indices};
use crate::x11::x11_error;

/// The name of the tap's helper thread.
const THREAD: &str = "jetty-x11-keys";

/// The core keyboard, which the server merges every keyboard into, and which the toolkit reads too.
fn core_keyboard() -> xkb::DeviceSpec {
    xkb::ID::USE_CORE_KBD.into()
}

/// What a helper thread's job gives.
pub(super) enum Done {
    /// The tap's connection, ready: its events selected, with the keymap and the modifiers read after.
    Connected(Box<Connected>),
    /// The keymap, read again.
    Read(XkbMap),
}

/// A job's outcome.
pub(super) type Outcome = Result<Done, PlatformError>;

/// The tap's connection, set up, with what it read.
pub(super) struct Connected {
    /// Its waits are bounded by a deadline already passed or soon to: the window thread only polls it.
    pub(super) conn: RustConnection<BoundedStream>,
    /// The keymap, read after the events were selected.
    pub(super) map: XkbMap,
    /// The effective real modifiers, read after the events were selected.
    pub(super) real: u8,
}

/// Starts a helper thread that runs `job` against `target` (for a connect, selecting on `window`), every wait ended
/// by `deadline` from its start, and sends its outcome on the returned channel. Returns at once.
///
/// # Errors
/// When the thread cannot be started.
pub(super) fn spawn(
    job: Job,
    target: Arc<Target>,
    window: Window,
    deadline: Duration,
) -> std::io::Result<Receiver<Outcome>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    thread::Builder::new()
        .name(THREAD.to_owned())
        .spawn(move || {
            let end = Instant::now() + deadline;
            let outcome = match job {
                Job::Connect => connect(&target, window, end).map(|c| Done::Connected(Box::new(c))),
                Job::Read => read(&target, end).map(Done::Read),
            };
            // The tap may be gone: then nobody wants the outcome.
            let _ = tx.send(outcome);
        })?;
    Ok(rx)
}

/// Connects to `target` and sets up the tap on `window`, by `deadline`: XKB 1.0 and detectable autorepeat for this
/// client (else the tap stays off), the keyboard's events (a new keyboard; a change to its key types, symbols or
/// virtual modifiers; a change to its effective modifiers, and no other state, so a mouse click sends nothing),
/// the window's key and focus events (core events, as the toolkit's, so its own still arrive), then the keymap and
/// the modifiers: read after the selection, so no change falls between.
///
/// # Errors
/// [`PlatformError::X11`] when the connection fails or misses `deadline`, the server lacks or refuses XKB or
/// detectable autorepeat, the window is gone, or a reply cannot be used.
pub(super) fn connect(
    target: &Target,
    window: Window,
    deadline: Instant,
) -> Result<Connected, PlatformError> {
    let (conn, _) = bounded::connect(target, deadline)?;
    use_xkb(&conn)?;
    let flags = conn
        .xkb_per_client_flags(
            core_keyboard(),
            PerClientFlag::DETECTABLE_AUTO_REPEAT,
            PerClientFlag::DETECTABLE_AUTO_REPEAT,
            0u32.into(),
            0u32.into(),
            0u32.into(),
        )
        .map_err(|e| x11_error("detectable autorepeat", &e))?
        .reply()
        .map_err(|e| x11_error("detectable autorepeat", &e))?;
    if !flags.value.contains(PerClientFlag::DETECTABLE_AUTO_REPEAT) {
        return Err(PlatformError::X11 {
            context: "detectable autorepeat",
            message: "the server refused it".to_owned(),
        });
    }
    let selected = select_keyboard_events(&conn)?;
    let watched = conn
        .change_window_attributes(
            window,
            &ChangeWindowAttributesAux::new().event_mask(
                EventMask::KEY_PRESS | EventMask::KEY_RELEASE | EventMask::FOCUS_CHANGE,
            ),
        )
        .map_err(|e| x11_error("select key events", &e))?;
    let map = MapCookies::send(&conn)?;
    let state = conn
        .xkb_get_state(core_keyboard())
        .map_err(|e| x11_error("keyboard state", &e))?;
    selected
        .check()
        .map_err(|e| x11_error("select keyboard events", &e))?;
    watched
        .check()
        .map_err(|e| x11_error("select key events", &e))?;
    let map = map.reply()?;
    let state = state.reply().map_err(|e| x11_error("keyboard state", &e))?;
    Ok(Connected {
        conn,
        map,
        real: mask_bits(state.mods),
    })
}

/// Reads the keymap on a short connection of its own to `target`, by `deadline`.
///
/// # Errors
/// [`PlatformError::X11`] as [`connect`], or when the keymap cannot be used.
pub(super) fn read(target: &Target, deadline: Instant) -> Result<XkbMap, PlatformError> {
    let (conn, _) = bounded::connect(target, deadline)?;
    use_xkb(&conn)?;
    read_map(&conn)
}

/// Reads the core keyboard's keymap on `conn`, which has asked for XKB, in one round trip.
///
/// # Errors
/// [`PlatformError::X11`] when a request fails or the keymap cannot be used.
pub(in crate::x11) fn read_map(conn: &impl Connection) -> Result<XkbMap, PlatformError> {
    MapCookies::send(conn)?.reply()
}

/// Asks for XKB 1.0 on `conn`: a client that has, gets the keyboard group in its core key events' state.
fn use_xkb(conn: &impl Connection) -> Result<(), PlatformError> {
    let version = conn
        .xkb_use_extension(1, 0)
        .map_err(|e| x11_error("XKB", &e))?
        .reply()
        .map_err(|e| x11_error("XKB", &e))?;
    if version.supported {
        Ok(())
    } else {
        Err(PlatformError::X11 {
            context: "XKB",
            message: format!(
                "the server refused version 1.0 (it has {}.{})",
                version.server_major, version.server_minor
            ),
        })
    }
}

/// Selects the core keyboard's `NewKeyboardNotify` (every detail), `MapNotify` (key types, symbols and virtual
/// modifiers) and `StateNotify` (the effective modifiers only).
fn select_keyboard_events<C: Connection>(
    conn: &C,
) -> Result<x11rb::cookie::VoidCookie<'_, C>, PlatformError> {
    let every = NKNDetail::KEYCODES | NKNDetail::GEOMETRY | NKNDetail::DEVICE_ID;
    let details = SelectEventsAux {
        new_keyboard_notify: Some(SelectEventsAuxNewKeyboardNotify {
            affect_new_keyboard: every,
            new_keyboard_details: every,
        }),
        state_notify: Some(SelectEventsAuxStateNotify {
            affect_state: StatePart::MODIFIER_STATE,
            state_details: StatePart::MODIFIER_STATE,
        }),
        ..SelectEventsAux::default()
    };
    // x11rb sets the request's `affectWhich` from the details it carries, `clear` and `selectAll`; `MapNotify`
    // carries none, so `selectAll` names it to put it there. The server then takes `MapNotify`'s parts from
    // `affectMap` and `map`.
    conn.xkb_select_events(
        core_keyboard(),
        EventType::from(0u16),
        EventType::MAP_NOTIFY,
        map_parts(),
        map_parts(),
        &details,
    )
    .map_err(|e| x11_error("select keyboard events", &e))
}

/// The requests that read the keymap, sent together so their replies take one round trip: `GetMap` with
/// [`map_parts`] in full, `GetNames` for the virtual modifiers' names, and the atoms of [`VIRTUAL_MOD_NAMES`].
struct MapCookies<'c, C: Connection> {
    map: x11rb::cookie::Cookie<'c, C, xkb::GetMapReply>,
    names: x11rb::cookie::Cookie<'c, C, xkb::GetNamesReply>,
    atoms: Vec<x11rb::cookie::Cookie<'c, C, x11rb::protocol::xproto::InternAtomReply>>,
}

impl<'c, C: Connection> MapCookies<'c, C> {
    /// Sends the requests on `conn`, which has asked for XKB.
    fn send(conn: &'c C) -> Result<Self, PlatformError> {
        let map = conn
            .xkb_get_map(
                core_keyboard(),
                map_parts(),
                0u16.into(),
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0,
                0u16.into(),
                0,
                0,
                0,
                0,
                0,
                0,
            )
            .map_err(|e| x11_error("keymap", &e))?;
        let names = conn
            .xkb_get_names(core_keyboard(), NameDetail::VIRTUAL_MOD_NAMES)
            .map_err(|e| x11_error("keymap names", &e))?;
        let atoms = VIRTUAL_MOD_NAMES
            .iter()
            .map(|name| conn.intern_atom(true, name.as_bytes()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| x11_error("keymap names", &e))?;
        Ok(Self { map, names, atoms })
    }

    /// Waits for the replies and makes the map.
    fn reply(self) -> Result<XkbMap, PlatformError> {
        let map = self.map.reply().map_err(|e| x11_error("keymap", &e))?;
        let names = self
            .names
            .reply()
            .map_err(|e| x11_error("keymap names", &e))?;
        let mut wanted: [Atom; 5] = [0; 5];
        for (slot, cookie) in wanted.iter_mut().zip(self.atoms) {
            *slot = cookie
                .reply()
                .map_err(|e| x11_error("keymap names", &e))?
                .atom;
        }
        let vmods = virtual_mod_indices(
            names.virtual_mods.into(),
            names
                .value_list
                .virtual_mod_names
                .as_deref()
                .unwrap_or_default(),
            wanted,
        );
        XkbMap::new(&map, vmods).map_err(|e| x11_error("keymap", &e))
    }
}
