//! Routing, logging and bookkeeping of the fake bus's clients and names.

use std::collections::HashMap;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use super::{BusInner, Client};
use crate::rule::BUS_NAME;
use crate::sync::lock;
use crate::{Message, MessageType, Signature, Value};

impl BusInner {
    pub(super) fn writer_for(&self, name: &str) -> Option<Arc<Mutex<UnixStream>>> {
        let state = lock(&self.state);
        let unique = if name.starts_with(':') {
            name
        } else {
            state.names.get(name)?.as_str()
        };
        state.clients.get(unique).map(|c| Arc::clone(&c.writer))
    }

    /// Logs `msg` and writes it to `to`, or broadcasts it when `to` is `None`. Returns whether
    /// a recipient was found. A call that wants a reply is recorded as pending until its reply is routed.
    pub(super) fn route(&self, msg: &Message, to: Option<&str>) -> bool {
        let writers: Vec<_> = {
            let mut state = lock(&self.state);
            state.log.push(msg.clone());
            match to {
                Some(name) => {
                    let unique = if name.starts_with(':') {
                        Some(name.to_owned())
                    } else {
                        state.names.get(name).cloned()
                    };
                    let writer = unique
                        .as_deref()
                        .and_then(|u| state.clients.get(u))
                        .map(|c| Arc::clone(&c.writer));
                    if let (Some(u), Some(_)) = (&unique, &writer) {
                        note_pending(&mut state.pending, msg, u);
                    }
                    writer.into_iter().collect()
                }
                None => state
                    .clients
                    .iter()
                    .filter(|(name, c)| {
                        c.accepts_broadcasts && msg.sender.as_deref() != Some(name.as_str())
                    })
                    .map(|(_, c)| Arc::clone(&c.writer))
                    .collect(),
            }
        };
        let found = !writers.is_empty();
        let Ok(bytes) = msg.encode() else {
            return found;
        };
        for writer in writers {
            // A client that went away is the reader's to notice.
            let _ = lock(&writer).write_all(&bytes);
        }
        found
    }

    /// Sends a message from the bus itself.
    pub(super) fn send_from_bus(&self, mut msg: Message, to: Option<&str>) {
        msg.sender = Some(BUS_NAME.to_owned());
        msg.serial = self.serial.fetch_add(1, Ordering::Relaxed);
        if let Some(to) = to {
            msg.destination = Some(to.to_owned());
        }
        self.route(&msg, to);
    }

    pub(super) fn reply(&self, call: &Message, to: &str, body: Vec<Value>, sig: &str) {
        if call.no_reply {
            return;
        }
        let mut msg = Message::method_return(call.serial);
        msg.signature = Signature::parse(sig).expect("a fixed signature");
        msg.body = body;
        self.send_from_bus(msg, Some(to));
    }

    pub(super) fn error(&self, call: &Message, to: &str, name: &str, text: &str) {
        if call.no_reply {
            return;
        }
        let mut msg = Message::error(call.serial, name);
        msg.signature = Signature::parse("s").expect("a fixed signature");
        msg.body = vec![Value::Str(text.to_owned())];
        self.send_from_bus(msg, Some(to));
    }

    pub(super) fn owner_changed(&self, name: &str, old: &str, new: &str) {
        let mut msg = Message::signal("/org/freedesktop/DBus", BUS_NAME, "NameOwnerChanged");
        msg.signature = Signature::parse("sss").expect("a fixed signature");
        msg.body = [name, old, new]
            .into_iter()
            .map(|s| Value::Str(s.to_owned()))
            .collect();
        self.send_from_bus(msg, None);
    }

    pub(super) fn name_signal(&self, member: &str, name: &str, to: &str) {
        let mut msg = Message::signal("/org/freedesktop/DBus", BUS_NAME, member);
        msg.signature = Signature::parse("s").expect("a fixed signature");
        msg.body = vec![Value::Str(name.to_owned())];
        self.send_from_bus(msg, Some(to));
    }

    pub(super) fn register(&self, writer: Arc<Mutex<UnixStream>>, control: UnixStream) -> String {
        let mut state = lock(&self.state);
        state.next_client += 1;
        let name = format!(":1.{}", state.next_client);
        state.clients.insert(
            name.clone(),
            Client {
                accepts_broadcasts: false,
                writer,
                control,
            },
        );
        name
    }

    pub(super) fn disconnect(&self, name: &str) {
        let (owned, unanswered): (Vec<String>, Vec<(String, u32)>) = {
            let mut state = lock(&self.state);
            state.clients.remove(name);
            let owned = state
                .names
                .iter()
                .filter(|(_, owner)| owner.as_str() == name)
                .map(|(n, _)| n.clone())
                .collect();
            state.names.retain(|_, owner| owner != name);
            let unanswered = state
                .pending
                .iter()
                .filter(|((caller, _), callee)| callee.as_str() == name && caller != name)
                .map(|(key, _)| key.clone())
                .collect();
            state
                .pending
                .retain(|(caller, _), callee| callee != name && caller != name);
            (owned, unanswered)
        };
        for n in owned {
            self.owner_changed(&n, name, "");
        }
        self.owner_changed(name, name, "");
        // dbus-daemon's answer to a call whose recipient left without replying.
        for (caller, serial) in unanswered {
            let mut msg = Message::error(serial, "org.freedesktop.DBus.Error.NoReply");
            msg.signature = Signature::parse("s").expect("a fixed signature");
            msg.body = vec![Value::Str(
                "Message recipient disconnected from message bus without replying".to_owned(),
            )];
            self.send_from_bus(msg, Some(&caller));
        }
    }
}

/// Records `msg` routed to the client `to` in `pending` if it is a call that wants a reply, and forgets the call a
/// reply answers.
pub(super) fn note_pending(pending: &mut HashMap<(String, u32), String>, msg: &Message, to: &str) {
    match msg.kind {
        MessageType::MethodCall if !msg.no_reply => {
            if let Some(caller) = &msg.sender {
                pending.insert((caller.clone(), msg.serial), to.to_owned());
            }
        }
        MessageType::MethodReturn | MessageType::Error => {
            if let Some(serial) = msg.reply_serial {
                pending.remove(&(to.to_owned(), serial));
            }
        }
        _ => {}
    }
}
