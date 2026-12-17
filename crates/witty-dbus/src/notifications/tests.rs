//! Notifications against a fake notification server on the in-process bus.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crossbeam_channel::{Receiver, RecvTimeoutError, unbounded};

use super::*;
use crate::testing::{FakeBus, FakePeer};
use crate::token::ManualClock;
use crate::{AppIdentity, Reply, RequestNameReply, release_name, request_name};

const WAIT: Duration = Duration::from_secs(5);

/// A notification server owning `org.freedesktop.Notifications`: it forwards every call to the returned channel,
/// answers `Notify` with ids 1, 2, …, and `GetCapabilities` with `actions`, `body`, `body-markup`.
fn fake_server(bus: &FakeBus) -> (FakePeer, Receiver<Message>) {
    let peer = bus.peer(NAME);
    let (tx, rx) = unbounded();
    let next = AtomicU32::new(1);
    peer.handle(PATH, move |m: &Message| {
        tx.send(m.clone()).unwrap();
        match m.member.as_deref() {
            Some("Notify") => Reply::Ok(
                Signature::fixed("u"),
                vec![Value::U32(next.fetch_add(1, Ordering::Relaxed))],
            ),
            Some("CloseNotification") => Reply::empty(),
            Some("GetCapabilities") => Reply::Ok(
                Signature::fixed("as"),
                vec![strings(&["actions", "body", "body-markup"])],
            ),
            _ => Reply::unknown_method(m),
        }
    });
    (peer, rx)
}

/// The unique bus name of `peer`.
fn unique(peer: &FakePeer) -> String {
    peer.connection().unique_name().to_owned()
}

fn emit(peer: &FakePeer, member: &str, sig: &str, body: Vec<Value>) {
    peer.emit(PATH, NAME, member, sig, body).unwrap();
}

fn token(peer: &FakePeer, id: u32, token: &str) {
    emit(
        peer,
        "ActivationToken",
        "us",
        vec![Value::U32(id), Value::Str(token.into())],
    );
}

fn action(peer: &FakePeer, id: u32, key: &str) {
    emit(
        peer,
        "ActionInvoked",
        "us",
        vec![Value::U32(id), Value::Str(key.into())],
    );
}

fn closed(peer: &FakePeer, id: u32) {
    emit(
        peer,
        "NotificationClosed",
        "uu",
        vec![Value::U32(id), Value::U32(2)],
    );
}

fn clicked(id: u32, token: Option<&str>) -> NotificationEvent {
    NotificationEvent::Clicked {
        id,
        token: token.map(str::to_owned),
    }
}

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

/// A channel for the client's events that nobody reads.
fn no_events() -> crossbeam_channel::Sender<NotificationEvent> {
    unbounded().0
}

fn note(summary: &str, body: &str, urgency: u8) -> Notification {
    Notification {
        summary: summary.into(),
        body: body.into(),
        urgency,
        expiry: Expiry::ServerDefault,
    }
}

mod drop;
mod events;
mod send;
mod server;
