//! The shared `ObjectHandler` contract on the in-process bus. The two tray objects are private to
//! this module's ancestors, so the other handlers run here alongside them.

use super::*;
use crate::ObjectHandler;

/// What the caller got back, with transport failures kept distinct from an object's error reply.
fn received(result: Result<Message, DbusError>) -> Reply {
    match result {
        Ok(m) => Reply::Ok(m.signature, m.body),
        Err(DbusError::Remote { name, message }) => Reply::Error(name, message),
        Err(e) => panic!("call failed: {e}"),
    }
}

/// A quiet call still runs, followed by a method outside the object's interface and a normal call.
/// Even after an error the caller gets the right answer, on the right serial.
fn conformance<H: ObjectHandler + 'static>(
    mut handler: H,
    mut call: Message,
    expected: &Reply,
    missing: fn(&Message) -> Reply,
) {
    let bus = FakeBus::new();
    let server = bus.connect();
    let caller = bus.connect();
    let (tx, rx) = unbounded();
    let record = move |msg: &Message| {
        let dispatch = thread::current();
        assert_eq!(dispatch.name(), Some("dbus-dispatch"));
        let reply = handler.call(msg);
        tx.send((msg.serial, dispatch.id())).unwrap();
        reply
    };
    server
        .export(call.path.as_deref().unwrap(), Box::new(record))
        .unwrap();
    call.destination = Some(server.unique_name().into());
    let mut quiet = call.clone();
    quiet.no_reply = true;
    let first = caller.send(quiet).unwrap();
    let mut unknown = call.clone();
    unknown.member = Some("NoSuchMethod".into());
    let other = missing(&unknown);
    assert_eq!(received(caller.call(unknown, WAIT)), other);
    assert_eq!(&received(caller.call(call, WAIT)), expected);

    // The final answer is a barrier on this connection's dispatch queue and the bus log.
    let answered: Vec<_> = bus
        .log()
        .into_iter()
        .filter(|m| m.sender.as_deref() == Some(server.unique_name()))
        .filter_map(|m| m.reply_serial)
        .collect();
    assert_eq!(answered.len(), 2);
    assert!(!answered.contains(&first));
    let seen: Vec<_> = rx.try_iter().collect();
    assert_eq!(seen.len(), 3);
    let dispatch = seen[0].1;
    assert_eq!(
        seen,
        [first, answered[0], answered[1]].map(|serial| (serial, dispatch))
    );
}

fn reads<H: ObjectHandler + 'static>(
    handler: H,
    path: &str,
    interface: &str,
    key: &str,
    value: Value,
) {
    let mut get = Message::method_call(path, "Get");
    get.interface = Some(PROPERTIES_INTERFACE.into());
    get.signature = Signature::fixed("ss");
    get.body = vec![Value::Str(interface.into()), Value::Str(key.into())];
    let expected = Reply::Ok(Signature::fixed("v"), vec![Value::Variant(Box::new(value))]);
    conformance(handler, get, &expected, Reply::unknown_method);
}

#[test]
fn properties() {
    let mut props = Properties::new();
    props.set("org.example.Test", "Count", Value::U32(7));
    reads(props, "/test", "org.example.Test", "Count", Value::U32(7));
}

fn item() -> Arc<Mutex<Item>> {
    let model = model();
    let identity = identity();
    let rendered = Rendered::of(&model, &identity).unwrap();
    Arc::new(Mutex::new(Item {
        props: item_properties(&rendered, &identity),
        menu: MenuBar::new(model.menu, rendered.menu),
        pairing: Pairing::new(Some(TOKEN_KEEP), Duration::ZERO),
        events: Box::new(|_| panic!("a property read emitted a click")),
        clock: system_clock(),
    }))
}

#[test]
fn tray_item() {
    reads(
        ItemObject(item()),
        ITEM_PATH,
        ITEM_INTERFACE,
        "Title",
        Value::Str(identity().item_title),
    );
}

#[test]
fn tray_menu() {
    reads(
        MenuObject(item()),
        MENU_PATH,
        DBUSMENU_INTERFACE,
        "Version",
        Value::U32(3),
    );
}

#[test]
fn mutable_closure() {
    let mut calls = 0;
    let count = move |msg: &Message| {
        calls += 1;
        if msg.member.as_deref() == Some("Count") {
            Reply::Ok(Signature::fixed("u"), vec![Value::U32(calls)])
        } else {
            Reply::unknown_method(msg)
        }
    };
    conformance(
        count,
        Message::method_call("/test", "Count"),
        &Reply::Ok(Signature::fixed("u"), vec![Value::U32(3)]),
        Reply::unknown_method,
    );
}

#[test]
fn fake_watcher() {
    // The test watcher forwards and acknowledges every call, even an unfamiliar one.
    let (tx, rx) = unbounded();
    let mut register = Message::method_call(WATCHER_PATH, "RegisterStatusNotifierItem");
    register.interface = Some(WATCHER_NAME.into());
    register.signature = Signature::fixed("s");
    register.body = vec![Value::Str(item_name())];
    conformance(watcher_handler(tx), register, &Reply::empty(), |_| {
        Reply::empty()
    });
    let calls: Vec<_> = rx.try_iter().map(|m| m.member.unwrap()).collect();
    assert_eq!(
        calls,
        [
            "RegisterStatusNotifierItem",
            "NoSuchMethod",
            "RegisterStatusNotifierItem"
        ]
    );
}
