//! One fake-bus client's connection: the server side of SASL, `Hello`, and the message loop.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};

use super::{BusInner, GUID};
use crate::rule::BUS_NAME;
use crate::sync::lock;
use crate::{Message, Value};

/// One client, on its own thread: SASL, `Hello`, then every message until the client goes away.
pub(super) fn serve(inner: &BusInner, stream: UnixStream) {
    let (Ok(writer), Ok(control)) = (stream.try_clone(), stream.try_clone()) else {
        return;
    };
    let writer = Arc::new(Mutex::new(writer));
    let mut reader = BufReader::new(stream);
    if !accept_sasl(&mut reader, &writer) {
        return;
    }
    let Some(hello) = read_message(&mut reader) else {
        return;
    };
    if hello.member.as_deref() != Some("Hello") || hello.destination.as_deref() != Some(BUS_NAME) {
        return; // a real bus disconnects a client whose first message is not Hello
    }
    let name = inner.register(writer, control);
    let mut logged = hello.clone();
    logged.sender = Some(name.clone());
    lock(&inner.state).log.push(logged);
    // dbus-daemon's order: the owner change, the reply, then NameAcquired.
    inner.owner_changed(&name, "", &name);
    inner.reply(&hello, &name, vec![Value::Str(name.clone())], "s");
    inner.name_signal("NameAcquired", &name, &name);

    while let Some(msg) = read_message(&mut reader) {
        inner.handle(&name, msg);
    }
    inner.disconnect(&name);
}

/// The server side of SASL EXTERNAL: accepts any uid.
pub(crate) fn accept_sasl(reader: &mut BufReader<UnixStream>, writer: &Mutex<UnixStream>) -> bool {
    let mut line = Vec::new();
    for _ in 0..16 {
        line.clear();
        match reader.by_ref().take(1024).read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => return false,
            Ok(_) => {}
        }
        let text = line.strip_prefix(b"\0").unwrap_or(&line);
        let answer = if text.starts_with(b"AUTH EXTERNAL ") {
            format!("OK {GUID}\r\n")
        } else if text == b"BEGIN\r\n" {
            return true;
        } else if text.starts_with(b"AUTH") {
            "REJECTED EXTERNAL\r\n".to_owned()
        } else {
            "ERROR\r\n".to_owned()
        };
        if lock(writer).write_all(answer.as_bytes()).is_err() {
            return false;
        }
    }
    false
}

/// The next message, or `None` when the client went away or sent something that does not decode (a real bus
/// disconnects such a client).
pub(crate) fn read_message(reader: &mut impl Read) -> Option<Message> {
    let mut prefix = [0u8; 16];
    reader.read_exact(&mut prefix).ok()?;
    let total = Message::needed(&prefix).ok()??;
    let mut bytes = vec![0u8; total];
    bytes.get_mut(..16)?.copy_from_slice(&prefix);
    reader.read_exact(bytes.get_mut(16..)?).ok()?;
    Message::decode(&bytes).ok().map(|(m, _)| m)
}
