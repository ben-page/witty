//! The window's X11 session: [`X11Session`], a client window's [`WindowSession`] on X11, and the pure handle
//! helpers that adopt the toolkit's display and window.

use std::ffi::{c_int, c_void};
use std::num::NonZeroU32;
use std::ptr::NonNull;
use std::time::Instant;

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use x11rb::protocol::xproto::Window;

use super::bounded::Target;
use super::keys::X11KeyTap;
use super::retry::Retry;
use super::token_time;
use super::{Link, X_DEADLINE, screen_index, x11_error};
use crate::keys::KeyTap;
use crate::{ActivationToken, Activator, PlatformError, TokenSource, WindowSession};

/// A client window's session on X11: a connection of its own to `DISPLAY`, which raises the window
/// ([`Activator`]), and the window's key tap ([`KeyTap`]: keypad keys, their main twins and the full modifier set),
/// on another connection of its own that a helper thread sets up, so no frame waits on it. Made by
/// [`window_session`](crate::window_session) for a window whose handles are Xlib or XCB; it captures the window's X
/// id and screen at creation.
///
/// A connection that failed (its setup, or a raise) is opened again by the next raise once a backoff is due: one
/// second after the first failure, doubling with each failure up to a minute.
///
/// [`activate`](Activator::activate) checks that the window it is given is on the display the session adopted (the
/// toolkit's `Display` or XCB connection and screen, compared, never dereferenced); the X window it raises is the
/// one captured at creation. The connection is our own, so dropping the session without
/// [`close`](WindowSession::close) is safe and releases it too. It stays on the window's thread (`!Send`, `!Sync`,
/// as the adopted display's address is).
pub struct X11Session {
    /// `None` while the connection is lost (its setup or a raise failed), and once
    /// [`close`](WindowSession::close) has released it.
    pub(super) link: Option<Link>,
    /// During a drop the position worker borrows the raise connection.
    pub(super) drop_query: Option<std::sync::mpsc::Receiver<Link>>,
    /// Where the connection goes: `DISPLAY`.
    pub(super) target: Target,
    /// The screen the display handle names.
    pub(super) screen: usize,
    /// When the next try to connect is due, while the connection is lost.
    pub(super) retry: Retry,
    /// The display the window's handle named at creation.
    pub(super) display: XDisplay,
    /// The window's X id.
    pub(super) window: Window,
    /// The window's key tap.
    pub(super) keys: X11KeyTap,
}

impl X11Session {
    /// None when the handles are not X11 (Xlib or XCB). A session for an X11 window, on a connection of its own to
    /// `DISPLAY` (the Xlib handle does not name its display, and Witty never opens a window on another one), using
    /// the screen the display handle names.
    ///
    /// Call it on the window's thread. Blocks for the raise's connection's setup and one roundtrip (the atoms), at
    /// most `X_DEADLINE` in all; the key tap connects on a helper thread. A failed setup still gives a session,
    /// without a connection: a raise connects once the backoff is due.
    ///
    /// # Errors
    /// [`PlatformError::X11`] when a handle is unavailable, the window handle names no X11 window, the display
    /// handle names a negative screen, or `DISPLAY` cannot be parsed.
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
        let target = Target::parse(None)?;
        let keys = X11KeyTap::new(target.clone(), window);
        Ok(Some(Self::on(
            target,
            screen,
            display,
            window,
            keys,
            Instant::now(),
        )))
    }

    /// A session for `window` on `display`, connected to `target`'s `screen` within `X_DEADLINE`; when that fails,
    /// without a connection, the first try due a backoff after `now`. `keys` is the window's key tap.
    pub(super) fn on(
        target: Target,
        screen: usize,
        display: XDisplay,
        window: Window,
        keys: X11KeyTap,
        now: Instant,
    ) -> Self {
        let mut retry = Retry::default();
        let link = Link::open(&target, Some(screen), Instant::now() + X_DEADLINE)
            .inspect_err(|e| {
                tracing::warn!(error = %e, "could not connect to the X server; raises retry later");
                retry.failed(now);
            })
            .ok();
        Self {
            link,
            drop_query: None,
            target,
            screen,
            retry,
            display,
            window,
            keys,
        }
    }

    pub(super) fn poll_drop(&mut self) {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.drop_query else {
            return;
        };
        match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => self.retry.failed(Instant::now()),
            Ok(link) => self.link = Some(link),
        }
        self.drop_query = None;
    }

    /// Whether a raise at `now` may succeed: the connection is open, or a try to open it is due.
    pub(super) fn ready(&self, now: Instant) -> bool {
        self.drop_query.is_none() && (self.link.is_some() || self.retry.due(now))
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
    // winit discards XdndPosition's coordinates. Query once when the drop
    // arrives, with no reconnect, at most one worker and no stale fallback.
    fn drop_position(
        &mut self,
        _hover: Option<(f32, f32)>,
        scale: f32,
        reply: std::sync::mpsc::Sender<(f32, f32)>,
    ) {
        use x11rb::protocol::xproto::ConnectionExt;
        let Some(link) = self.link.take() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.drop_query = Some(rx);
        let deadline = Instant::now() + std::time::Duration::from_millis(50);
        let window = self.window;
        let _ = std::thread::Builder::new()
            .name("witty-x11-drop".into())
            .spawn(move || {
                link.conn.stream().bound(deadline);
                let position = link
                    .conn
                    .query_pointer(window)
                    .ok()
                    .and_then(|cookie| cookie.reply().ok());
                let Some(pos) = position else {
                    return;
                };
                let _ = tx.send(link);
                if pos.same_screen && Instant::now() <= deadline {
                    let _ =
                        reply.send((f32::from(pos.win_x) / scale, f32::from(pos.win_y) / scale));
                }
            });
    }

    /// Pumps the key tap: takes what its helper thread finished and the key events that have arrived, without
    /// waiting. The raise's connection reads no events.
    fn pump(&mut self, _window: &dyn HasDisplayHandle) {
        self.poll_drop();
        self.keys.pump(Instant::now());
    }

    /// The window's key tap: no records until its connection is ready, and none while it is lost.
    fn keys(&mut self) -> &mut dyn KeyTap {
        &mut self.keys
    }

    /// None: winit's X11 tokens carry their input's time already, so the client asks the toolkit.
    fn tokens(&mut self) -> Option<&mut dyn TokenSource> {
        None
    }

    /// This session, while its connection is open or a try to open it is due: none between tries, so the window
    /// asks for attention.
    fn activator(&mut self) -> Option<&mut dyn Activator> {
        if self.ready(Instant::now()) {
            Some(self)
        } else {
            None
        }
    }

    /// Destroys our window and closes our connections (the key tap's without waiting; a helper thread still
    /// running ends by its own deadline).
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
    /// written, and a server that is hung would cost every later raise the deadline again. Without a connection,
    /// the session connects again once its backoff is due, within the raise's `X_DEADLINE`; between tries it has no
    /// activator, so the window asks for attention.
    ///
    /// # Errors
    /// [`PlatformError::X11`] when `window` is not on the adopted display, the token carries no time (no `_TIME`
    /// suffix, or a time of 0: the session never sends `CurrentTime`), the connection is lost and the backoff is not
    /// due, or the connection failed or did not take the messages within `X_DEADLINE`.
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
        self.raise_at(token, Instant::now())
    }
}

impl X11Session {
    /// [`activate`](Activator::activate) past its display check, at `now` on the backoff's clock: checks the token
    /// with no I/O; without a connection, connects when the backoff is due, else fails at once; then raises. The
    /// connect and the raise share one `X_DEADLINE`.
    pub(super) fn raise_at(
        &mut self,
        token: &ActivationToken,
        now: Instant,
    ) -> Result<(), PlatformError> {
        let Some(time) = token_time(token.as_str()) else {
            return Err(PlatformError::X11 {
                context: "activate",
                message: "the token carries no X server time".to_owned(),
            });
        };
        let deadline = Instant::now() + X_DEADLINE;
        if self.link.is_none() && self.retry.due(now) {
            match Link::open(&self.target, Some(self.screen), deadline) {
                Ok(link) => {
                    tracing::debug!("reconnected to the X server");
                    self.link = Some(link);
                }
                Err(e) => {
                    tracing::debug!(error = %e, "could not reconnect to the X server");
                    self.retry.failed(now);
                    return Err(e);
                }
            }
        }
        let Some(link) = self.link.as_ref() else {
            return Err(PlatformError::X11 {
                context: "activate",
                message: "the connection is lost and its backoff is not due".to_owned(),
            });
        };
        link.conn.stream().bound(deadline);
        let sent = link.activate(self.window, time, token);
        match &sent {
            Ok(()) => self.retry.succeeded(),
            Err(e) => {
                tracing::debug!(error = %e, "the raise failed; dropping the X connection");
                self.link = None;
                self.retry.failed(now);
            }
        }
        sent
    }
}

/// The X display a window's handles name: the toolkit's Xlib `Display` or XCB connection (compared, never
/// dereferenced) and the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct XDisplay {
    pub(super) connection: Option<NonNull<c_void>>,
    pub(super) screen: c_int,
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
