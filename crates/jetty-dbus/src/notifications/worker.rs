//! The notification worker: reads the server's signals and pairs each click with its activation token.

use std::time::Instant;

use crossbeam_channel::{Receiver, Sender, after, never, select};

use super::{CLICK_GRACE, DEFAULT_ACTION, NotificationEvent};
use crate::token::{Clock, Pairing};
use crate::{Message, Value};

/// What reaches the worker, in the order the bus sent it.
pub(super) enum Incoming {
    Signal(ServerSignal),
    /// The name's new owner (`None`: nobody).
    OwnerChanged(Option<String>),
}

/// What one of the server's signals says.
pub(super) enum ServerSignal {
    Token(u32, String),
    Clicked(u32),
    Closed(u32),
}

/// Reads one of the server's signals; `None` for one of no interest (another action, another member, or
/// arguments that do not match the specification). An action reported by its key `default` or by `click_label`
/// is a click.
pub(super) fn read_signal(msg: &Message, click_label: &str) -> Option<ServerSignal> {
    match (msg.member.as_deref()?, msg.body.as_slice()) {
        ("ActivationToken", [Value::U32(id), Value::Str(token)]) => {
            Some(ServerSignal::Token(*id, token.clone()))
        }
        ("ActionInvoked", [Value::U32(id), Value::Str(key)])
            if key == DEFAULT_ACTION || key == click_label =>
        {
            Some(ServerSignal::Clicked(*id))
        }
        ("NotificationClosed", [Value::U32(id), Value::U32(_reason)]) => {
            Some(ServerSignal::Closed(*id))
        }
        (member, _) => {
            tracing::trace!(member, "ignoring a notification server signal");
            None
        }
    }
}

/// The worker: pairs tokens with clicks and sends the events, until `stop` is dropped, the connection ends, or
/// nobody receives the events.
pub(super) fn pair_signals<E: From<NotificationEvent>>(
    signals: &Receiver<Incoming>,
    stop: &Receiver<()>,
    events: &Sender<E>,
    clock: &Clock,
) {
    let mut pairing: Pairing<u32, u32> = Pairing::new(None, CLICK_GRACE);
    loop {
        let timer = pairing
            .deadline()
            .map_or_else(never, |d| after(d.saturating_duration_since(clock())));
        let incoming = select! {
            recv(signals) -> item => match item {
                Ok(item) => Some(item),
                Err(_) => return,
            },
            recv(stop) -> _ => return,
            recv(timer) -> _ => None,
        };
        let now: Instant = clock();
        // A click whose grace has passed goes first: a token arriving now is too late for it.
        let mut ready: Vec<NotificationEvent> =
            pairing.expire(now).into_iter().map(clicked).collect();
        let signal = match incoming {
            Some(Incoming::Signal(signal)) => Some(signal),
            Some(Incoming::OwnerChanged(owner)) => {
                // The old server's tokens and half-paired clicks mean nothing to the new one.
                pairing = Pairing::new(None, CLICK_GRACE);
                ready.push(NotificationEvent::ServerChanged { owner });
                None
            }
            None => None,
        };
        match signal {
            Some(ServerSignal::Token(id, token)) => {
                ready.extend(pairing.token(id, &token, now).map(clicked));
            }
            Some(ServerSignal::Clicked(id)) => {
                ready.extend(pairing.action(id, id, now).into_iter().map(clicked));
            }
            Some(ServerSignal::Closed(id)) => {
                ready.extend(pairing.forget(&id).map(clicked));
                ready.push(NotificationEvent::Closed { id });
            }
            None => {}
        }
        for event in ready {
            if events.send(E::from(event)).is_err() {
                return;
            }
        }
    }
}

fn clicked((id, token): (u32, Option<String>)) -> NotificationEvent {
    NotificationEvent::Clicked { id, token }
}
