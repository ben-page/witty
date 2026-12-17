//! The connection's two threads: the reader (`dbus-read`), which routes every frame without blocking on a
//! consumer, and the dispatcher (`dbus-dispatch`), which runs exported objects' handlers and sends their
//! replies.

use std::fs::File;
use std::io::{self, BufReader, Read};
use std::os::unix::net::UnixStream;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender, TrySendError};

use super::describe;
use super::shared::{Delivery, Shared, State, owner_in};
use crate::message::{FrameLength, frame_length, reply_serial_in};
use crate::object::error_name;
use crate::sync::lock;
use crate::value::Type;
use crate::{DbusError, MAX_MESSAGE, Message, MessageType, Reply, Signature, Value};

pub(super) fn read_loop(
    shared: &Arc<Shared>,
    mut reader: BufReader<UnixStream>,
    calls: &Sender<Message>,
) {
    let mut guard = EndGuard { shared, why: None };
    let why = loop {
        match read_frame(&mut reader) {
            Ok(Frame::Message(bytes)) => match Message::decode(&bytes) {
                Ok((msg, _)) => route(shared, calls, msg),
                Err(DbusError::UnknownMessageType(kind)) => {
                    tracing::debug!(kind, "ignoring a message of unknown type");
                }
                Err(e) => match fail_waiter(shared, reply_serial_in(&bytes), e) {
                    Ok(serial) => {
                        tracing::debug!(serial, "a reply does not decode; its call failed");
                    }
                    Err(e) => tracing::warn!(error = %e, "skipping a message that does not decode"),
                },
            },
            Ok(Frame::Skipped { len, reply_serial }) => {
                let too_large = DbusError::TooLarge {
                    what: "reply length",
                    len,
                    cap: MAX_MESSAGE as u64,
                };
                match fail_waiter(shared, reply_serial, too_large) {
                    Ok(serial) => {
                        tracing::debug!(
                            len,
                            serial,
                            "a reply is too large to read; its call failed"
                        );
                    }
                    Err(_) => {
                        tracing::warn!(len, "skipped a message larger than this client accepts");
                    }
                }
            }
            Err(e) => break e,
        }
    };
    guard.why = Some(why);
}

/// Fails the call waiting for the reply `reply_serial` with `error`, which says why the reply cannot be read.
/// Returns the serial, or `error` back when it names no pending call (a non-reply, or a reply nobody waits for).
fn fail_waiter(
    shared: &Shared,
    reply_serial: Option<u32>,
    error: DbusError,
) -> Result<u32, DbusError> {
    let Some((serial, tx)) = reply_serial
        .and_then(|serial| Some((serial, lock(&shared.state).pending.remove(&serial)?)))
    else {
        return Err(error);
    };
    // The caller may have just timed out; then the error is dropped with the channel.
    let _ = tx.send(Err(error));
    Ok(serial)
}

/// Ends the connection when the reader stops, however it stops: a panic while routing still fails the pending
/// calls and closes the signal channels.
struct EndGuard<'a> {
    shared: &'a Shared,
    /// Why the reader stopped; `None` when it is unwinding from a panic.
    why: Option<DbusError>,
}

impl Drop for EndGuard<'_> {
    fn drop(&mut self) {
        let why = self.why.take().unwrap_or_else(|| {
            tracing::error!("the bus reader thread panicked; ending the connection");
            DbusError::Disconnected
        });
        self.shared.end(&why);
    }
}

fn route(shared: &Shared, calls: &Sender<Message>, msg: Message) {
    match msg.kind {
        MessageType::MethodReturn | MessageType::Error => {
            let waiter = msg
                .reply_serial
                .and_then(|serial| lock(&shared.state).pending.remove(&serial));
            if let Some(tx) = waiter {
                // The caller may have just timed out; then the reply is dropped with the channel.
                let _ = tx.send(Ok(msg));
            } else {
                tracing::debug!(
                    reply_serial = msg.reply_serial,
                    "dropping a reply nobody waits for"
                );
            }
        }
        MessageType::Signal => deliver(shared, &msg),
        // `Disconnected` means the connection is ending: nothing to answer.
        MessageType::MethodCall => {
            if let Err(TrySendError::Full(msg)) = calls.try_send(msg) {
                tracing::warn!(call = %describe(&msg), "too many calls waiting; refusing one");
                answer(
                    shared,
                    &msg,
                    Reply::Error(
                        error_name::LIMITS_EXCEEDED.to_owned(),
                        "too many calls waiting".to_owned(),
                    ),
                );
            }
        }
    }
}

/// Applies an owner change, then offers a signal to every matching subscription; removes those whose consumer is
/// gone and takes their rules off the bus (without waiting for the bus's answer: the reader never blocks on a
/// reply).
fn deliver(shared: &Shared, msg: &Message) {
    let mut gone = Vec::new();
    {
        let mut state = lock(&shared.state);
        state.track_owner(msg);
        let State {
            subscriptions,
            owners,
            ..
        } = &mut *state;
        subscriptions.retain_mut(|sub| {
            if !sub.rule.matches(msg, owner_in(owners, &sub.rule)) {
                return true;
            }
            match (sub.sink)(msg) {
                Delivery::Ignored => true,
                Delivery::Delivered => {
                    if let Some(dropped) = sub.drops.delivered() {
                        tracing::info!(
                            rule = %sub.rule.to_rule_string(),
                            dropped,
                            "a signal subscriber is keeping up again"
                        );
                    }
                    true
                }
                Delivery::Full => {
                    if sub.drops.dropped() {
                        tracing::warn!(
                            rule = %sub.rule.to_rule_string(),
                            "a signal subscriber is not keeping up; dropping signals until it does"
                        );
                    }
                    true
                }
                Delivery::Closed => {
                    gone.push(sub.rule.clone());
                    false
                }
            }
        });
    }
    for rule in gone {
        shared.remove_match(rule.to_rule_string());
        if let Some(name) = rule.well_known_sender() {
            shared.release_owner_watch(name);
        }
    }
}

pub(super) fn dispatch_loop(shared: &Shared, calls: &Receiver<Message>) {
    for msg in calls {
        let reply = run_handler(shared, &msg);
        answer(shared, &msg, reply);
    }
}

/// The handler's reply to `msg`, or `UnknownObject`, or `Failed` when the handler panics.
/// `org.freedesktop.DBus.Peer` is answered here, for every path, as the specification asks.
fn run_handler(shared: &Shared, msg: &Message) -> Reply {
    if msg.interface.as_deref() == Some(PEER_INTERFACE) {
        return peer(msg);
    }
    let path = msg.path.as_deref().unwrap_or_default();
    let handler = lock(&shared.objects).get(path).cloned();
    let Some(handler) = handler else {
        return Reply::Error(
            error_name::UNKNOWN_OBJECT.to_owned(),
            format!("no object at {path}"),
        );
    };
    let mut handler = lock(&handler);
    catch_unwind(AssertUnwindSafe(|| handler.call(msg))).unwrap_or_else(|_| {
        tracing::error!(call = %describe(msg), path, "an object handler panicked");
        Reply::Error(
            error_name::FAILED.to_owned(),
            "the handler failed".to_owned(),
        )
    })
}

/// The interface every object answers, whatever its path.
const PEER_INTERFACE: &str = "org.freedesktop.DBus.Peer";
/// Where the machine id is kept: systemd's file, then D-Bus's own.
const MACHINE_ID_FILES: [&str; 2] = ["/etc/machine-id", "/var/lib/dbus/machine-id"];

/// `org.freedesktop.DBus.Peer`: `Ping` and `GetMachineId`.
fn peer(msg: &Message) -> Reply {
    match msg.member.as_deref() {
        Some("Ping") => Reply::empty(),
        Some("GetMachineId") => match machine_id() {
            Some(id) => Reply::Ok(Signature::of(&Type::Str), vec![Value::Str(id)]),
            None => Reply::Error(
                error_name::FAILED.to_owned(),
                "no machine id on this system".to_owned(),
            ),
        },
        _ => Reply::unknown_method(msg),
    }
}

/// The machine id (32 hex digits) from the first file that holds one; at most 64 bytes of each file are read.
fn machine_id() -> Option<String> {
    MACHINE_ID_FILES.iter().find_map(|path| {
        let mut text = String::new();
        File::open(path)
            .and_then(|f| f.take(64).read_to_string(&mut text))
            .ok()?;
        let id = text.trim();
        (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())).then(|| id.to_owned())
    })
}

/// Sends `reply` to the call `msg`, unless the call was flagged no-reply or the reply is `Ignore`. A reply that
/// cannot be encoded becomes `Failed`.
fn answer(shared: &Shared, msg: &Message, reply: Reply) {
    if msg.no_reply {
        return;
    }
    let mut out = match reply {
        Reply::Ok(signature, body) => {
            let mut out = Message::method_return(msg.serial);
            out.signature = signature;
            out.body = body;
            out
        }
        Reply::Error(name, text) => error_reply(msg.serial, &name, &text),
        Reply::Ignore => return,
    };
    out.destination.clone_from(&msg.sender);
    match shared.send(out) {
        Ok(_) | Err(DbusError::Disconnected | DbusError::Io(_)) => {}
        Err(e) => {
            tracing::warn!(error = %e, call = %describe(msg), "a handler's reply cannot be sent");
            let mut failed = error_reply(msg.serial, error_name::FAILED, "invalid reply");
            failed.destination.clone_from(&msg.sender);
            let _ = shared.send(failed);
        }
    }
}

fn error_reply(serial: u32, name: &str, text: &str) -> Message {
    let mut out = Message::error(serial, name);
    out.signature = Signature::of(&Type::Str);
    out.body = vec![Value::Str(text.to_owned())];
    out
}

/// The specification's largest message (128 MiB). A frame over [`MAX_MESSAGE`] but within this is read and
/// discarded; a larger one is a broken stream.
const MAX_FRAME: u64 = 1 << 27;

/// One frame from the stream.
pub(super) enum Frame {
    /// A whole message's bytes, at most [`MAX_MESSAGE`].
    Message(Vec<u8>),
    /// A frame over [`MAX_MESSAGE`], read and discarded without its body being stored.
    Skipped {
        /// The whole frame's length.
        len: u64,
        /// The reply serial of a `MethodReturn` or `Error` whose header fields fit in [`MAX_MESSAGE`] and decode.
        reply_serial: Option<u32>,
    },
}

/// Reads one frame. An error means the stream cannot continue: EOF, a socket error, or a prefix that does not
/// start a frame (after which nothing can be trusted to).
pub(super) fn read_frame(reader: &mut impl Read) -> Result<Frame, DbusError> {
    let mut prefix = [0u8; 16];
    match reader.read_exact(&mut prefix) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Err(DbusError::Disconnected),
        Err(e) => return Err(e.into()),
    }
    let FrameLength { total, fields_end } = frame_length(&prefix)?;
    if total > MAX_FRAME {
        return Err(DbusError::TooLarge {
            what: "frame length",
            len: total,
            cap: MAX_FRAME,
        });
    }
    if total > MAX_MESSAGE as u64 {
        return skip_frame(reader, &prefix, total, fields_end);
    }
    let Ok(total) = usize::try_from(total) else {
        return Err(DbusError::Malformed("a frame length past usize"));
    };
    // `total` is at most MAX_MESSAGE here: the only allocation sized from the peer is capped.
    let mut bytes = vec![0u8; total];
    bytes[..prefix.len()].copy_from_slice(&prefix);
    read_rest(reader, &mut bytes[prefix.len()..])?;
    Ok(Frame::Message(bytes))
}

/// Discards a frame over [`MAX_MESSAGE`] whose 16-byte `prefix` has been read, without storing its body. Its header
/// fields are read first when they fit in [`MAX_MESSAGE`], for the reply serial of a reply.
fn skip_frame(
    reader: &mut impl Read,
    prefix: &[u8],
    total: u64,
    fields_end: u64,
) -> Result<Frame, DbusError> {
    let mut read = prefix.len() as u64;
    let mut reply_serial = None;
    if let Some(end) = usize::try_from(fields_end)
        .ok()
        .filter(|&end| end <= MAX_MESSAGE)
    {
        let mut header = vec![0u8; end];
        header[..prefix.len()].copy_from_slice(prefix);
        read_rest(reader, &mut header[prefix.len()..])?;
        reply_serial = reply_serial_in(&header);
        read = fields_end;
    }
    // `fields_end` is at most `total`, which pads it to 8 and adds the body.
    let wanted = total.saturating_sub(read);
    let skipped = io::copy(&mut reader.by_ref().take(wanted), &mut io::sink())?;
    if skipped != wanted {
        return Err(DbusError::Disconnected);
    }
    Ok(Frame::Skipped {
        len: total,
        reply_serial,
    })
}

/// Fills `buf` from the stream; the stream ending first is [`DbusError::Disconnected`].
fn read_rest(reader: &mut impl Read, buf: &mut [u8]) -> Result<(), DbusError> {
    match reader.read_exact(buf) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => Err(DbusError::Disconnected),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests;
