//! The window's X11 session, and the tray's click tokens: a connection of our own to the X server (x11rb's
//! pure-Rust `RustConnection` to `DISPLAY`), never the toolkit's, whose event queue is winit's.
//!
//! [`X11Session`] is a client window's [`WindowSession`] on X11, with one capability: its [`Activator`] raises the
//! window by sending `_NET_ACTIVE_WINDOW` to the root window, carrying the X server time of the input that made the
//! token (the decimal digits after the token's last `_TIME`, [`token_time`]), then ends the token's startup
//! notification (`remove:`). It makes no tokens (winit's X11 tokens already carry their input's time), and has no
//! key tap ([`NoKeyTap`]). It reads no events: `pump` does nothing.
//!
//! [`server_time`] and [`click_token`] are the tray's: when the host gives no token with a click, the tray reads the
//! X server's current time (a zero-length property append on a window of its own and the `PropertyNotify` it
//! causes, the standard way) and starts a startup notification (`new:`) with an ID carrying that time.
//!
//! The compositing query (`compositing.rs`) reads the owner of the `_NET_WM_CM_S<screen>` selection.
//!
//! Startup-notification messages go to the root window as `ClientMessage`s of format 8 with event mask
//! `PropertyChange` (the freedesktop startup-notification spec), naming as their window an unmapped `InputOnly`
//! window this connection created for the purpose; it is destroyed with the connection.

mod bounded;
pub(crate) mod compositing;
#[cfg(test)]
mod fake_server;
#[cfg(test)]
mod hung_server_tests;
mod token;

use std::ffi::{c_int, c_void};
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::connection::Connection as _;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;

use self::bounded::{BoundedStream, Target};
use self::token::startup_messages;
pub use self::token::token_time;
use crate::keys::{KeyTap, NoKeyTap};
use crate::{ActivationToken, Activator, PlatformError, TokenSource, WindowSession};

/// How long one call on our connection may take, every blocking step together: [`server_time`] and
/// [`click_token`] from connecting to their last flush, [`X11Session::new`] and each
/// [`activate`](Activator::activate). A local server answers the whole call in a few milliseconds and a busy one in
/// tens; past this the server is taken as hung and the call fails, so the tray goes on without a token and a window
/// thread without the raise.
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

/// A client window's session on X11: a connection of its own to `DISPLAY`, which raises the window
/// ([`Activator`]). Made by [`window_session`](crate::window_session) for a window whose handles are Xlib or XCB;
/// it captures the window's X id and screen at creation.
///
/// [`activate`](Activator::activate) checks that the window it is given is on the display the session adopted (the
/// toolkit's `Display` or XCB connection and screen, compared, never dereferenced); the X window it raises is the
/// one captured at creation. The connection is our own, so dropping the session without
/// [`close`](WindowSession::close) is safe and releases it too. It stays on the window's thread (`!Send`, `!Sync`,
/// as the adopted display's address is).
pub struct X11Session {
    /// `None` once [`close`](WindowSession::close) has released it.
    link: Option<Link>,
    /// The display the window's handle named at creation.
    display: XDisplay,
    /// The window's X id.
    window: Window,
    /// The session's key tap: none on X11 (#361).
    no_keys: NoKeyTap,
}

impl X11Session {
    /// None when the handles are not X11 (Xlib or XCB). A session for an X11 window, on a connection of its own to
    /// `DISPLAY` (the Xlib handle does not name its display, and Jetty never opens a window on another one), using
    /// the screen the display handle names.
    ///
    /// Call it on the window's thread. Blocks for the connection's setup and one roundtrip (the atoms), at most
    /// `X_DEADLINE` in all.
    ///
    /// # Errors
    /// [`PlatformError::X11`] when a handle is unavailable, the window handle names no X11 window, the connection
    /// fails or is not set up within `X_DEADLINE`, or the display has no such screen.
    pub fn new(
        handles: &(impl HasDisplayHandle + HasWindowHandle),
    ) -> Result<Option<Self>, PlatformError> {
        let display_handle = handles
            .display_handle()
            .map_err(|e| x11_error("display handle", &e))?;
        if x11_display(display_handle.as_raw()).is_none() {
            return Ok(None);
        }
        let window_handle = handles
            .window_handle()
            .map_err(|e| x11_error("window handle", &e))?;
        let Some((display, window)) = x11_pair(display_handle.as_raw(), window_handle.as_raw())
        else {
            return Err(PlatformError::X11 {
                context: "window handle",
                message: "the window handle names no X11 window".to_owned(),
            });
        };
        let screen = screen_index(display.screen)?;
        let link = Link::open(
            &Target::parse(None)?,
            Some(screen),
            Instant::now() + X_DEADLINE,
        )?;
        Ok(Some(Self {
            link: Some(link),
            display,
            window,
            no_keys: NoKeyTap,
        }))
    }

    /// Whether `window` is on the display this session adopted.
    fn adopted(&self, window: &dyn HasDisplayHandle) -> bool {
        window
            .display_handle()
            .ok()
            .and_then(|handle| x11_display(handle.as_raw()))
            == Some(self.display)
    }
}

impl WindowSession for X11Session {
    /// Nothing: the session reads no events.
    fn pump(&mut self, _window: &dyn HasDisplayHandle) {}

    /// No key tap on X11 (#361).
    fn keys(&mut self) -> &mut dyn KeyTap {
        &mut self.no_keys
    }

    /// None: winit's X11 tokens carry their input's time already, so the client asks the toolkit.
    fn tokens(&mut self) -> Option<&mut dyn TokenSource> {
        None
    }

    /// This session, while its connection is open: not after [`close`](WindowSession::close), nor after an
    /// activation failed on it.
    fn activator(&mut self) -> Option<&mut dyn Activator> {
        if self.link.is_some() {
            Some(self)
        } else {
            None
        }
    }

    /// Destroys our window and closes our connection.
    fn close(mut self: Box<Self>, _window: &dyn HasDisplayHandle) {
        drop(self.link.take());
    }
}

impl Activator for X11Session {
    /// Asks the window manager to activate the window with the time in `token` (`_NET_ACTIVE_WINDOW` to the root
    /// window: source indication 1, the time, no currently active window), then ends the token's startup
    /// notification (`remove:`; for a token that started none it does nothing), and flushes, within `X_DEADLINE`.
    ///
    /// When the connection fails or does not take the messages in time, the session drops it: a request may be half
    /// written, and a server that is hung would cost every later raise the deadline again. The session then has no
    /// activator and does not reconnect, so the window's later raises ask for attention at once.
    ///
    /// # Errors
    /// [`PlatformError::X11`] when `window` is not on the adopted display, the token carries no time (no `_TIME`
    /// suffix, or a time of 0: the session never sends `CurrentTime`), the session is closed, or the connection
    /// failed or did not take the messages within `X_DEADLINE`.
    fn activate(
        &mut self,
        window: &dyn HasDisplayHandle,
        token: &ActivationToken,
    ) -> Result<(), PlatformError> {
        if !self.adopted(window) {
            return Err(PlatformError::X11 {
                context: "activate",
                message: "the window is not on the session's display".to_owned(),
            });
        }
        self.raise(token)
    }
}

impl X11Session {
    /// [`activate`](Activator::activate) past its display check.
    fn raise(&mut self, token: &ActivationToken) -> Result<(), PlatformError> {
        let Some(time) = token_time(token.as_str()) else {
            return Err(PlatformError::X11 {
                context: "activate",
                message: "the token carries no X server time".to_owned(),
            });
        };
        let Some(link) = self.link.as_ref() else {
            return Err(PlatformError::X11 {
                context: "activate",
                message: "the session is closed".to_owned(),
            });
        };
        link.conn.stream().bound(Instant::now() + X_DEADLINE);
        let sent = link.activate(self.window, time, token);
        if sent.is_err() {
            self.link = None;
        }
        sent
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

/// The X display a window's handles name: the toolkit's Xlib `Display` or XCB connection (compared, never
/// dereferenced) and the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct XDisplay {
    connection: Option<NonNull<c_void>>,
    screen: c_int,
}

/// The screen a display handle names, as an index.
pub(crate) fn screen_index(screen: c_int) -> Result<usize, PlatformError> {
    usize::try_from(screen).map_err(|_| PlatformError::X11 {
        context: "screen",
        message: format!("the display handle names screen {screen}"),
    })
}

/// The X display in `handle`; `None` when it is not Xlib or XCB. Pure: dereferences nothing.
fn x11_display(handle: RawDisplayHandle) -> Option<XDisplay> {
    match handle {
        RawDisplayHandle::Xlib(d) => Some(XDisplay {
            connection: d.display,
            screen: d.screen,
        }),
        RawDisplayHandle::Xcb(d) => Some(XDisplay {
            connection: d.connection,
            screen: d.screen,
        }),
        _ => None,
    }
}

/// The X display and window id when both handles are X11 (Xlib or XCB) and the window id is one (non-zero, 32
/// bits); `None` for any other pair. Pure: dereferences nothing.
fn x11_pair(display: RawDisplayHandle, window: RawWindowHandle) -> Option<(XDisplay, Window)> {
    let display = x11_display(display)?;
    let window = match window {
        RawWindowHandle::Xlib(w) => Window::try_from(w.window).ok()?,
        RawWindowHandle::Xcb(w) => w.window.get(),
        _ => return None,
    };
    NonZeroU32::new(window).map(|w| (display, w.get()))
}

fn x11_error(context: &'static str, e: &dyn std::fmt::Display) -> PlatformError {
    PlatformError::X11 {
        context,
        message: e.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use raw_window_handle::{
        DisplayHandle, HandleError, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle,
        XcbDisplayHandle, XcbWindowHandle, XlibDisplayHandle, XlibWindowHandle,
    };

    use super::*;

    /// Handles without pointers: a display, and no window at all (a non-X11 display must give `None` before the
    /// window is even asked for).
    struct Handles(DisplayHandle<'static>);

    impl HasDisplayHandle for Handles {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Ok(self.0)
        }
    }

    impl HasWindowHandle for Handles {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    fn dangling() -> NonNull<c_void> {
        NonNull::<u8>::dangling().cast()
    }

    #[test]
    fn non_x11_handles_give_none() {
        for display in [
            DisplayHandle::windows(),
            DisplayHandle::web(),
            DisplayHandle::appkit(),
        ] {
            assert!(
                matches!(X11Session::new(&Handles(display)), Ok(None)),
                "{display:?} is not X11"
            );
        }
    }

    #[test]
    fn an_x11_pair_gives_its_display_and_window() {
        // Raw handles: never dereferenced here, so a dangling pointer is fine (and safe to build).
        let xlib = RawDisplayHandle::Xlib(XlibDisplayHandle::new(Some(dangling()), 1));
        let xcb = RawDisplayHandle::Xcb(XcbDisplayHandle::new(Some(dangling()), 0));
        let xlib_window = RawWindowHandle::Xlib(XlibWindowHandle::new(7));
        let xcb_window = RawWindowHandle::Xcb(XcbWindowHandle::new(NonZeroU32::MIN));
        let on = |screen| XDisplay {
            connection: Some(dangling()),
            screen,
        };
        assert_eq!(x11_pair(xlib, xlib_window), Some((on(1), 7)), "Xlib");
        assert_eq!(x11_pair(xcb, xcb_window), Some((on(0), 1)), "XCB");
        assert_eq!(x11_pair(xlib, xcb_window), Some((on(1), 1)), "mixed");
    }

    #[test]
    fn only_an_x11_pair_with_a_window_id_is_adopted() {
        let wayland = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(dangling()));
        let wl_window = RawWindowHandle::Wayland(WaylandWindowHandle::new(dangling()));
        let xlib = RawDisplayHandle::Xlib(XlibDisplayHandle::new(None, 0));
        let xlib_window = RawWindowHandle::Xlib(XlibWindowHandle::new(7));
        assert_eq!(x11_pair(wayland, xlib_window), None, "Wayland display");
        assert_eq!(x11_pair(xlib, wl_window), None, "Wayland window");
        let none = RawWindowHandle::Xlib(XlibWindowHandle::new(0));
        assert_eq!(x11_pair(xlib, none), None, "no window (0)");
        let wide = RawWindowHandle::Xlib(XlibWindowHandle::new(1 << 32));
        assert_eq!(x11_pair(xlib, wide), None, "an id wider than X's 32 bits");
    }

    #[test]
    fn displays_differ_by_connection_and_screen() {
        let a = dangling();
        let b = NonNull::<u32>::dangling().cast::<c_void>();
        assert_ne!(a, b, "the test needs two distinct pointers");
        let xlib =
            |p, screen| x11_display(RawDisplayHandle::Xlib(XlibDisplayHandle::new(p, screen)));
        assert!(xlib(Some(a), 0).is_some(), "an Xlib display");
        assert_eq!(xlib(Some(a), 0), xlib(Some(a), 0), "the same display");
        assert_ne!(xlib(Some(a), 0), xlib(Some(b), 0), "another connection");
        assert_ne!(xlib(Some(a), 0), xlib(Some(a), 1), "another screen");
        let wayland = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(a));
        assert_eq!(x11_display(wayland), None, "a Wayland display");
    }
}
