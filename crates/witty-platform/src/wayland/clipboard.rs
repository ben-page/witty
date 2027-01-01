//! The clipboard without a window or the keyboard focus, through `ext_data_control_manager_v1`, on a Wayland
//! connection of its own ([`clipboard_holds`](crate::clipboard_holds) and
//! [`offer_if_empty`](crate::offer_if_empty)).
//!
//! An ordinary Wayland client reads and sets the clipboard only while it has the keyboard focus. An upgrade replaces
//! windows that may be unfocused or not drawn at all, so it asks here instead. Both functions find nothing where the
//! compositor does not offer the protocol.
//!
//! The text offered is served by a thread that lives until another program (or this window, through the toolkit) sets
//! the clipboard, or the process ends. Each reader gets a thread of its own, so one that does not read holds up no
//! other; at most [`MAX_READERS`] are served at once.

use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use rustix::pipe::{PipeFlags, pipe_with};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, delegate_noop, event_created_child,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_device_v1::{
    self, EVT_DATA_OFFER_OPCODE, ExtDataControlDeviceV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_manager_v1::ExtDataControlManagerV1;
use wayland_protocols::ext::data_control::v1::client::ext_data_control_offer_v1::{
    self, ExtDataControlOfferV1,
};
use wayland_protocols::ext::data_control::v1::client::ext_data_control_source_v1::{
    self, ExtDataControlSourceV1,
};

use crate::ClipboardOffer;
use crate::unix::child::wait_readable;

/// The names plain text goes by, the preferred one first (those the toolkit's clipboard offers and takes).
const TEXT: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];
/// The most readers served at once; one more gets nothing.
const MAX_READERS: usize = 16;

/// A connection of our own to the session's compositor; `None` where there is none. Not with `WAYLAND_SOCKET`, whose
/// one connection is the toolkit's.
fn connect() -> Option<Connection> {
    if std::env::var_os("WAYLAND_SOCKET").is_some() {
        return None;
    }
    Connection::connect_to_env().ok()
}

/// See [`clipboard_holds`](crate::clipboard_holds).
pub(crate) fn holds(text: &str, wait: Duration) -> Option<bool> {
    holds_on(&connect()?, text, wait)
}

/// See [`offer_if_empty`](crate::offer_if_empty).
pub(crate) fn offer_if_empty(text: &str) -> ClipboardOffer {
    connect().map_or(ClipboardOffer::Unsupported, |conn| offer_on(&conn, text))
}

/// Whether the clipboard of `conn`'s compositor holds `text`, its owner given `wait` to send it.
fn holds_on(conn: &Connection, text: &str, wait: Duration) -> Option<bool> {
    let clipboard = Clipboard::open(conn)?;
    let Some(offer) = &clipboard.state.selection else {
        return Some(false);
    };
    let Some(mime) = TEXT.iter().find(|t| offer.mimes.iter().any(|m| m == *t)) else {
        return Some(false);
    };
    let (read, write) = pipe_with(PipeFlags::CLOEXEC).ok()?;
    offer.proxy.receive((*mime).to_owned(), write.as_fd());
    conn.flush().ok()?;
    // Ours would hold the pipe open past the owner's end.
    drop(write);
    // Line ends may have been converted on the way, so a text may come back longer, but never twice as long.
    let most = text.len().saturating_mul(2);
    let read = read_until(read, most, Instant::now() + wait)?;
    Some(
        String::from_utf8(read)
            .is_ok_and(|read| read.replace("\r\n", "\n") == text.replace("\r\n", "\n")),
    )
}

/// Puts `text` on the clipboard of `conn`'s compositor if nothing is on it, and serves it from a thread.
fn offer_on(conn: &Connection, text: &str) -> ClipboardOffer {
    let Some(mut clipboard) = Clipboard::open(conn) else {
        return ClipboardOffer::Unsupported;
    };
    if clipboard.state.selection.is_some() {
        return ClipboardOffer::Taken;
    }
    clipboard.state.text = text.into();
    let source = clipboard
        .manager
        .create_data_source(&clipboard.queue.handle(), ());
    for mime in TEXT {
        source.offer(mime.to_owned());
    }
    clipboard.device.set_selection(Some(&source));
    if clipboard.queue.roundtrip(&mut clipboard.state).is_err() {
        return ClipboardOffer::Unsupported;
    }
    let served = thread::Builder::new()
        .name("witty-clipboard".into())
        .spawn(move || clipboard.serve());
    match served {
        Ok(_) => ClipboardOffer::Made,
        Err(e) => {
            tracing::warn!(error = %e, "could not serve the clipboard");
            ClipboardOffer::Unsupported
        }
    }
}

/// What `from` sends, up to its end or to just past `most` bytes; `None` when it has not ended by `deadline`.
fn read_until(from: OwnedFd, most: usize, deadline: Instant) -> Option<Vec<u8>> {
    let mut from = File::from(from);
    let mut text = Vec::new();
    let mut chunk = [0; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if !wait_readable(&from, Some(left)).ok()? {
            return None;
        }
        match from.read(&mut chunk).ok()? {
            0 => return Some(text),
            n => text.extend_from_slice(chunk.get(..n)?),
        }
        if text.len() > most {
            return Some(text);
        }
    }
}

/// The first seat's clipboard, and what it held when it was opened.
struct Clipboard {
    queue: EventQueue<State>,
    manager: ExtDataControlManagerV1,
    device: ExtDataControlDeviceV1,
    state: State,
}

/// A selection another client offers.
struct Offer {
    proxy: ExtDataControlOfferV1,
    mimes: Vec<String>,
}

#[derive(Default)]
struct State {
    /// Offers introduced and not yet named as a selection.
    introduced: Vec<Offer>,
    /// What the clipboard holds.
    selection: Option<Offer>,
    /// Whether the compositor said what the clipboard holds.
    told: bool,
    /// Our text was replaced, or the seat is gone.
    ended: bool,
    /// The text we offer.
    text: Arc<str>,
}

impl Clipboard {
    /// `None` when the compositor offers no data control or no seat, or the connection fails.
    fn open(conn: &Connection) -> Option<Self> {
        let (globals, mut queue) = registry_queue_init::<State>(conn).ok()?;
        let qh = queue.handle();
        let manager = globals
            .bind::<ExtDataControlManagerV1, _, _>(&qh, 1..=1, ())
            .ok()?;
        let seat = globals.bind::<WlSeat, _, _>(&qh, 1..=1, ()).ok()?;
        let device = manager.get_data_device(&seat, &qh, ());
        let mut state = State::default();
        queue.roundtrip(&mut state).ok()?;
        (state.told && !state.ended).then_some(Self {
            queue,
            manager,
            device,
            state,
        })
    }

    /// Answers readers until our text is replaced or the connection ends.
    fn serve(mut self) {
        while !self.state.ended && self.queue.blocking_dispatch(&mut self.state).is_ok() {}
    }
}

impl State {
    /// The introduced offer `proxy` names, taken out.
    fn introduced(&mut self, proxy: &ExtDataControlOfferV1) -> Option<Offer> {
        let at = self.introduced.iter().position(|o| o.proxy == *proxy)?;
        Some(self.introduced.swap_remove(at))
    }

    /// Writes our text to `to` on a thread of its own.
    fn send(&self, to: OwnedFd) {
        // One count is ours; each reader being served holds another.
        if Arc::strong_count(&self.text) > MAX_READERS {
            return;
        }
        let text = Arc::clone(&self.text);
        let sent = thread::Builder::new()
            .name("witty-clip-send".into())
            .spawn(move || {
                // A reader that went away wants no more.
                let _ = File::from(to).write_all(text.as_bytes());
            });
        if let Err(e) = sent {
            tracing::warn!(error = %e, "could not send the clipboard's text");
        }
    }
}

impl Dispatch<ExtDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ExtDataControlDeviceV1,
        event: ext_data_control_device_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => state.introduced.push(Offer {
                proxy: id,
                mimes: Vec::new(),
            }),
            ext_data_control_device_v1::Event::Selection { id } => {
                let new = id.and_then(|id| state.introduced(&id));
                if let Some(old) = std::mem::replace(&mut state.selection, new) {
                    old.proxy.destroy();
                }
                state.told = true;
            }
            ext_data_control_device_v1::Event::PrimarySelection { id } => {
                if let Some(primary) = id.and_then(|id| state.introduced(&id)) {
                    primary.proxy.destroy();
                }
            }
            ext_data_control_device_v1::Event::Finished => state.ended = true,
            _ => {}
        }
    }

    event_created_child!(State, ExtDataControlDeviceV1, [
        EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ExtDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        offer: &ExtDataControlOfferV1,
        event: ext_data_control_offer_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_data_control_offer_v1::Event::Offer { mime_type } = event
            && let Some(o) = state.introduced.iter_mut().find(|o| o.proxy == *offer)
        {
            o.mimes.push(mime_type);
        }
    }
}

impl Dispatch<ExtDataControlSourceV1, ()> for State {
    fn event(
        state: &mut Self,
        source: &ExtDataControlSourceV1,
        event: ext_data_control_source_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ext_data_control_source_v1::Event::Send { fd, .. } => state.send(fd),
            ext_data_control_source_v1::Event::Cancelled => {
                source.destroy();
                state.ended = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    /// The seat we took is the one we keep; one that goes ends the device (`finished`).
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ExtDataControlManagerV1);

#[cfg(test)]
mod tests;
