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
    reply_to_hello(inner, &hello, &name);
    inner.name_signal("NameAcquired", &name, &name);

    while let Some(msg) = read_message(&mut reader) {
        inner.handle(&name, msg);
    }
    inner.disconnect(&name);
}

fn reply_to_hello(inner: &BusInner, hello: &Message, name: &str) {
    inner.reply(hello, name, vec![Value::Str(name.to_owned())], "s");
    lock(&inner.state)
        .clients
        .get_mut(name)
        .expect("this thread owns the registered client")
        .accepts_broadcasts = true;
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

#[test]
fn a_client_receives_broadcasts_only_after_its_hello_reply() {
    let bus = super::FakeBus::new();
    let inner = &bus.inner;
    let (mut client, server) = UnixStream::pair().unwrap();
    client
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let name = inner.register(Arc::new(Mutex::new(server.try_clone().unwrap())), server);
    // A broadcast arrives while the bus has assigned a name but has yet to reply.
    inner.owner_changed("org.example.Busy", "", ":1.20");
    let mut hello = Message::method_call("/org/freedesktop/DBus", "Hello");
    hello.serial = 1;
    reply_to_hello(inner, &hello, &name);
    inner.owner_changed("org.example.Later", "", ":1.21");

    assert_eq!(read_message(&mut client).unwrap().reply_serial, Some(1));
    assert_eq!(
        read_message(&mut client).unwrap().body[0],
        Value::Str("org.example.Later".into())
    );
}
