//! The window's X11 session, and the tray's click tokens: connections of our own to the X server (x11rb's
//! pure-Rust `RustConnection` to `DISPLAY`), never the toolkit's, whose event queue is winit's.
//!
//! [`X11Session`] is a client window's [`WindowSession`](crate::WindowSession) on X11, with two capabilities. Its
//! [`Activator`](crate::Activator) raises the window by sending `_NET_ACTIVE_WINDOW` to the root window, carrying
//! the X server time of the input that made the token (the decimal digits after the token's last `_TIME`,
//! [`token_time`]), then ends the token's startup notification (`remove:`); when that connection's setup or a raise
//! fails, a later raise connects again once a backoff is due (`retry`). Its key tap (`keys`) reads keypad keys,
//! their main twins and the full modifier set from core key events on the window and XKB's keyboard events, on a
//! connection of its own that a helper thread sets up, so `pump` never waits on the server. It makes no tokens
//! (winit's X11 tokens already carry their input's time).
//!
//! [`server_time`] and [`click_token`] are the tray's: when the host gives no token with a click, the tray reads the
//! X server's current time (a zero-length property append on a window of its own and the `PropertyNotify` it
//! causes, the standard way) and starts a startup notification (`new:`) with an ID carrying that time.
//!
//! Startup-notification messages go to the root window as `ClientMessage`s of format 8 with event mask
//! `PropertyChange` (the freedesktop startup-notification spec), naming as their window an unmapped `InputOnly`
//! window this connection created for the purpose; it is destroyed with the connection.
//!
//! Modules: `bounded` makes connections whose every wait ends by a deadline, and `lookup` does a connect's name
//! lookups and file reads within one; `retry` is the backoff between tries; `session` is [`X11Session`]; `token`
//! reads a token's time and builds the startup-notification messages; `compositing` reads the owner of the `_NET_WM_CM_S<screen>` selection; `keymap` holds XKB's keymap
//! as the server sends it (`GetMap`), resolved in Rust with no library; `keys` is the key tap. Tests:
//! `fake_server` is an X server of our own on a Unix socket, for `hung_server_tests` and `reconnect_tests`; `xvfb`
//! starts a private Xvfb for the ignored tests.

mod bounded;
pub(crate) mod compositing;
#[cfg(test)]
mod fake_server;
#[cfg(test)]
mod hung_server_tests;
mod keymap;
mod keys;
mod lookup;
#[cfg(test)]
mod reconnect_tests;
mod retry;
mod session;
mod token;
#[cfg(test)]
mod xvfb;

use std::ffi::c_int;
use std::time::{Duration, Instant};

use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

use self::bounded::{BoundedStream, Target};
pub use self::session::X11Session;
use self::token::startup_messages;
pub use self::token::token_time;
use crate::{ActivationToken, PlatformError};

/// How long one call on our connection may take, every blocking step together: [`server_time`] and
/// [`click_token`] from connecting to their last flush, [`X11Session::new`] and each
/// [`activate`](Activator::activate), its reconnect included. A local server answers the whole call in a few
/// milliseconds and a busy one in tens; past this the server is taken as hung and the call fails, so the tray goes on
/// without a token and a window thread without the raise.
const X_DEADLINE: Duration = Duration::from_millis(500);

/// `_NET_ACTIVE_WINDOW`'s source indication for a request from an application (EWMH).
const SOURCE_APPLICATION: u32 = 1;

x11rb::atom_manager! {
    /// The atoms the session and the tray name.
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_STARTUP_INFO_BEGIN,
        _NET_STARTUP_INFO,
        _JETTY_SERVER_TIME,
    }
}

/// The X server's current time, read on a connection of its own to `display` (`None`: `DISPLAY`): a zero-length
/// property append on a window of its own, and the time of the `PropertyNotify` it causes.
///
/// Every blocking step, from the connect to the `PropertyNotify`, ends within `X_DEADLINE` in all.
///
/// # Errors
/// [`PlatformError::X11`] when the connection fails, the server reports an error, or the call does not finish within
/// `X_DEADLINE`.
pub fn server_time(display: Option<&str>) -> Result<u32, PlatformError> {
    server_time_at(&Target::parse(display)?)
}

/// [`server_time`] on `target`.
fn server_time_at(target: &Target) -> Result<u32, PlatformError> {
    Link::open(target, None, Instant::now() + X_DEADLINE)?.server_time()
}

/// A token for a click the tray received, when the host gave none: reads the X server's current time
/// ([`server_time`]'s way) on a connection of its own to `display` (`None`: `DISPLAY`), starts a startup notification
/// `new: ID=jetty-tray<pid>_TIME<time> NAME=<name> SCREEN=<screen>` and returns the ID. Every blocking step, from
/// the connect to the message's flush, ends within `X_DEADLINE` in all.
///
/// # Errors
/// [`PlatformError::X11`] as [`server_time`], or when the message cannot be sent.
pub fn click_token(display: Option<&str>, name: &str) -> Result<ActivationToken, PlatformError> {
    click_token_at(&Target::parse(display)?, name)
}

/// [`click_token`] on `target`.
fn click_token_at(target: &Target, name: &str) -> Result<ActivationToken, PlatformError> {
    let link = Link::open(target, None, Instant::now() + X_DEADLINE)?;
    let time = link.server_time()?;
    let id = format!("jetty-tray{}_TIME{time}", std::process::id());
    // Always valid (ASCII letters, digits, `-` and `_`); checked by the type all the same.
    let token = ActivationToken::new(&id).ok_or_else(|| PlatformError::X11 {
        context: "click token",
        message: format!("{id:?} is not a valid activation token"),
    })?;
    let screen = link.screen.to_string();
    link.send_startup("new", &[("ID", &id), ("NAME", name), ("SCREEN", &screen)])?;
    link.flush()?;
    Ok(token)
}

/// A connection of our own, with the root window of the screen we use, a window of our own and the atoms we name.
struct Link {
    /// Its waits end by a deadline ([`BoundedStream`]).
    conn: RustConnection<BoundedStream>,
    /// The screen's number.
    screen: usize,
    /// The screen's root window.
    root: Window,
    /// Ours: unmapped, `InputOnly`, `PropertyChange` selected; the sender startup messages name, and the window
    /// [`Link::server_time`] changes a property on.
    window: Window,
    atoms: Atoms,
}

impl Link {
    /// Connects to `target` and makes our window on `screen` (`None`: the display's default), by `deadline`, which
    /// the connection keeps until [`BoundedStream::bound`] moves it.
    fn open(
        target: &Target,
        screen: Option<usize>,
        deadline: Instant,
    ) -> Result<Self, PlatformError> {
        let (conn, default_screen) = bounded::connect(target, deadline)?;
        let screen = screen.unwrap_or(default_screen);
        let root = conn
            .setup()
            .roots
            .get(screen)
            .map(|s| s.root)
            .ok_or_else(|| PlatformError::X11 {
                context: "screen",
                message: format!("the display has no screen {screen}"),
            })?;
        let atoms = Atoms::new(&conn).map_err(|e| x11_error("intern atoms", &e))?;
        let window = conn.generate_id().map_err(|e| x11_error("window id", &e))?;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            -1,
            -1,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )
        .map_err(|e| x11_error("create window", &e))?;
        let atoms = atoms.reply().map_err(|e| x11_error("intern atoms", &e))?;
        Ok(Self {
            conn,
            screen,
            root,
            window,
            atoms,
        })
    }

    /// Sends a startup-notification message to the root window, in 20-byte `ClientMessage`s.
    fn send_startup(&self, kind: &str, fields: &[(&str, &str)]) -> Result<(), PlatformError> {
        for (i, chunk) in startup_messages(kind, fields).into_iter().enumerate() {
            let message_type = if i == 0 {
                self.atoms._NET_STARTUP_INFO_BEGIN
            } else {
                self.atoms._NET_STARTUP_INFO
            };
            let event = ClientMessageEvent::new(8, self.window, message_type, chunk);
            self.conn
                .send_event(false, self.root, EventMask::PROPERTY_CHANGE, event)
                .map_err(|e| x11_error("startup notification", &e))?;
        }
        Ok(())
    }

    /// The server's current time: appends nothing to a property of our window and waits, until the connection's
    /// deadline, for the `PropertyNotify` that reports it.
    fn server_time(&self) -> Result<u32, PlatformError> {
        let property = self.atoms._JETTY_SERVER_TIME;
        self.conn
            .change_property(
                PropMode::APPEND,
                self.window,
                property,
                AtomEnum::STRING,
                8,
                0,
                &[],
            )
            .map_err(|e| x11_error("server time", &e))?;
        self.flush()?;
        loop {
            match self
                .conn
                .wait_for_event()
                .map_err(|e| x11_error("server time", &e))?
            {
                Event::PropertyNotify(e) if e.window == self.window && e.atom == property => {
                    return Ok(e.time);
                }
                Event::Error(e) => return Err(x11_error("server time", &format!("{e:?}"))),
                _ => {}
            }
        }
    }

    /// Sends `_NET_ACTIVE_WINDOW` for `window` with `time`, then the `remove:` that ends `token`'s startup
    /// notification, and flushes.
    fn activate(
        &self,
        window: Window,
        time: u32,
        token: &ActivationToken,
    ) -> Result<(), PlatformError> {
        let event = ClientMessageEvent::new(
            32,
            window,
            self.atoms._NET_ACTIVE_WINDOW,
            [SOURCE_APPLICATION, time, x11rb::NONE, 0, 0],
        );
        self.conn
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )
            .map_err(|e| x11_error("_NET_ACTIVE_WINDOW", &e))?;
        self.send_startup("remove", &[("ID", token.as_str())])?;
        self.flush()
    }

    /// Sends our requests now.
    fn flush(&self) -> Result<(), PlatformError> {
        self.conn.flush().map_err(|e| x11_error("flush", &e))
    }
}

impl Drop for Link {
    /// Destroys our window (closing the connection would too) and flushes; past the connection's deadline, only
    /// what the socket takes at once.
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.window);
        let _ = self.conn.flush();
    }
}

/// The screen a display handle names, as an index.
pub(crate) fn screen_index(screen: c_int) -> Result<usize, PlatformError> {
    usize::try_from(screen).map_err(|_| PlatformError::X11 {
        context: "screen",
        message: format!("the display handle names screen {screen}"),
    })
}

fn x11_error(context: &'static str, e: &dyn std::fmt::Display) -> PlatformError {
    PlatformError::X11 {
        context,
        message: e.to_string(),
    }
}
