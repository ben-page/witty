//! The tray item and its menu against a fake status notifier watcher on the in-process bus.

use std::time::Duration;

use crossbeam_channel::{Receiver, unbounded};

use super::*;
use crate::testing::{FakeBus, FakePeer};
use crate::token::ManualClock;
use crate::{
    AppIdentity, MatchRule, Message, PROPERTIES_INTERFACE, Properties, Reply, Signature,
    error_name, name_has_owner, name_owner_changes, request_name,
};

const WAIT: Duration = Duration::from_secs(5);

/// An application's identity whose every string differs from Witty's: nothing of Witty's is built in.
fn identity() -> AppIdentity {
    AppIdentity {
        name: "Example App".into(),
        notification_icon: "org.example.app".into(),
        desktop_entry: "org.example.App".into(),
        item_id: "example-app".into(),
        item_title: "Example App".into(),
        click_label: "Open".into(),
    }
}

/// A channel for the item's events that nobody reads.
fn no_events() -> crossbeam_channel::Sender<TrayEvent> {
    unbounded().0
}

fn item_name() -> String {
    format!("org.kde.StatusNotifierItem-{}-1", std::process::id())
}

/// A handler for the watcher's object that forwards every call and answers it.
fn watcher_handler(
    tx: crossbeam_channel::Sender<Message>,
) -> impl FnMut(&Message) -> Reply + Send + 'static {
    move |m: &Message| {
        tx.send(m.clone()).unwrap();
        Reply::empty()
    }
}

/// A status notifier watcher on its own connection; its calls arrive on the returned channel.
fn watcher(bus: &FakeBus) -> (FakePeer, Receiver<Message>) {
    let peer = bus.peer(WATCHER_NAME);
    let (tx, rx) = unbounded();
    peer.handle(WATCHER_PATH, watcher_handler(tx));
    (peer, rx)
}

/// A watcher that is ready (its object exported) before it takes the name, as a restarting host is.
fn ready_watcher(bus: &FakeBus) -> (Connection, Receiver<Message>) {
    let c = bus.connect();
    let (tx, rx) = unbounded();
    c.export(WATCHER_PATH, Box::new(watcher_handler(tx)))
        .unwrap();
    request_name(&c, WATCHER_NAME).unwrap();
    (c, rx)
}

/// Closes `watcher` and waits until the bus has released its name (`observer` watches it).
fn close_watcher(observer: &Connection, watcher: &Connection) {
    let changes = name_owner_changes(observer, WATCHER_NAME).unwrap();
    watcher.close();
    while changes.recv_timeout(WAIT).unwrap().1.is_some() {}
}

fn assert_registered(calls: &Receiver<Message>, by: &Connection) {
    let m = calls.recv_timeout(WAIT).unwrap();
    assert_eq!(m.member.as_deref(), Some("RegisterStatusNotifierItem"));
    assert_eq!(m.interface.as_deref(), Some(WATCHER_NAME));
    assert_eq!(m.body, vec![Value::Str(item_name())]);
    assert_eq!(m.sender.as_deref(), Some(by.unique_name()));
}

fn action(id: u32, label: &str) -> MenuItem {
    MenuItem::Action {
        id,
        label: label.into(),
        enabled: true,
        visible: true,
    }
}

fn model() -> TrayModel {
    TrayModel {
        tooltip: "Witty".into(),
        attention: false,
        icon_pixmaps: vec![(2, (0..16).collect())],
        menu: vec![
            MenuItem::Submenu {
                id: 7,
                label: "work — window 1".into(),
                visible: true,
                items: vec![action(1, "claude — Needs you")],
            },
            MenuItem::Separator { id: 8 },
            action(2, "Open Overview"),
        ],
    }
}

fn pixmap(size: i32, bytes: &[u8]) -> Value {
    Value::Struct(vec![
        Value::I32(size),
        Value::I32(size),
        Value::Bytes(bytes.to_vec()),
    ])
}

fn pixmaps(list: Vec<Value>) -> Value {
    Value::Array(Signature::fixed("(iiay)"), list)
}

/// A call from `c` to the item's object `path`.
fn call(
    c: &Connection,
    path: &str,
    interface: &str,
    member: &str,
    sig: &str,
    body: Vec<Value>,
) -> Result<Message, DbusError> {
    let mut m = Message::method_call(path, member);
    m.destination = Some(item_name());
    m.interface = Some(interface.into());
    m.signature = Signature::parse(sig).unwrap();
    m.body = body;
    c.call(m, WAIT)
}

fn item_call(c: &Connection, member: &str, sig: &str, body: Vec<Value>) -> Message {
    call(c, ITEM_PATH, ITEM_INTERFACE, member, sig, body).unwrap()
}

fn menu_call(
    c: &Connection,
    member: &str,
    sig: &str,
    body: Vec<Value>,
) -> Result<Message, DbusError> {
    call(c, MENU_PATH, DBUSMENU_INTERFACE, member, sig, body)
}

fn get(c: &Connection, name: &str) -> Value {
    let reply = call(
        c,
        ITEM_PATH,
        PROPERTIES_INTERFACE,
        "Get",
        "ss",
        vec![Value::Str(ITEM_INTERFACE.into()), Value::Str(name.into())],
    )
    .unwrap();
    match reply.body.as_slice() {
        [Value::Variant(v)] => (**v).clone(),
        other => panic!("{other:?}"),
    }
}

fn event(c: &Connection, id: i32) -> Result<Message, DbusError> {
    menu_call(
        c,
        "Event",
        "isvu",
        vec![
            Value::I32(id),
            Value::Str("clicked".into()),
            Value::Variant(Box::new(Value::I32(0))),
            Value::U32(0),
        ],
    )
}

fn provide_token(c: &Connection, token: &str) {
    item_call(
        c,
        "ProvideXdgActivationToken",
        "s",
        vec![Value::Str(token.into())],
    );
}

fn activate(c: &Connection) {
    item_call(c, "Activate", "ii", vec![Value::I32(0), Value::I32(0)]);
}

/// Has `c` emit a `Sync` signal and waits for it on `sync` (the host's subscription): every signal `c` emitted
/// before it has reached the host by then, so a channel holding none is "no more", not "not yet".
fn synced(c: &Connection, sync: &Receiver<Message>) {
    c.emit("/sync", "org.example.Sync", "Sync", "", vec![])
        .unwrap();
    sync.recv_timeout(WAIT).unwrap();
}

mod claim;
mod handlers;
mod introspection;
mod menu;
mod methods;
mod properties;
mod registration;
