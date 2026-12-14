//! The connection's signal subscriptions: registering a sink and a rule, and ending one.

use std::sync::atomic::Ordering;

use crossbeam_channel::{Receiver, TrySendError, bounded};

use super::drops::DropLog;
use super::shared::{Delivery, Sink, Subscription};
use super::{BUS_CALL_TIMEOUT, Connection, SIGNAL_QUEUE, bus_method};
use crate::sync::lock;
use crate::{DbusError, MatchRule, Message, Value};

impl Connection {
    /// Subscribes to the signals `rule` matches: adds the rule on the bus and filters locally (see
    /// [`MatchRule`]). The channel holds [`SIGNAL_QUEUE`] signals; past that, signals are dropped, with one warning
    /// per run of drops and an info with the run's count when delivery resumes.
    /// Dropping the receiver removes the rule from the bus only when the next matching signal arrives, so for a
    /// name that stays unowned (or a rule nothing matches) the rule stays until the connection ends. The channel
    /// closes when the connection ends.
    ///
    /// # Errors
    /// What [`Connection::call`] returns for `AddMatch`.
    pub fn signals(&self, rule: MatchRule) -> Result<Receiver<Message>, DbusError> {
        let (tx, rx) = bounded(SIGNAL_QUEUE);
        let _id = self.subscribe(
            rule,
            Box::new(move |m: &Message| match tx.try_send(m.clone()) {
                Ok(()) => Delivery::Delivered,
                Err(TrySendError::Full(_)) => Delivery::Full,
                Err(TrySendError::Disconnected(_)) => Delivery::Closed,
            }),
        )?;
        Ok(rx)
    }

    /// Registers `sink` for the signals `rule` matches, then adds the rule on the bus (in that order, so no signal
    /// the bus starts sending is missed). A well-known sender's owner is resolved and tracked first. Returns the
    /// subscription's id, for [`Connection::unsubscribe`].
    pub(crate) fn subscribe(&self, rule: MatchRule, sink: Sink) -> Result<u64, DbusError> {
        self.subscribe_noting(rule, sink, None).map(|(id, _)| id)
    }

    /// Ends subscription `id` at once, without waiting for the bus (see `Shared::unsubscribe`).
    pub(crate) fn unsubscribe(&self, id: u64) {
        self.shared().unsubscribe(id);
    }

    /// [`Connection::subscribe`], also returning the tracked owner of the well-known name `owner_of` (one that an
    /// earlier subscription names as its sender) as it stood when `sink` was registered: the reader applies owner
    /// changes and delivers signals under the same lock, so a change applied before is in the answer and one
    /// applied after reaches `sink` (if its rule matches the change). `None`: the name has no owner, or nothing
    /// watches it. The subscription's id comes first.
    pub(crate) fn subscribe_noting(
        &self,
        rule: MatchRule,
        sink: Sink,
        owner_of: Option<&str>,
    ) -> Result<(u64, Option<String>), DbusError> {
        let shared = self.shared();
        let watched = rule.well_known_sender().map(str::to_owned);
        if let Some(name) = &watched {
            self.watch_owner(name)?;
        }
        let id = shared.next_subscription.fetch_add(1, Ordering::Relaxed);
        let rule_string = rule.to_rule_string();
        let (registered, owner) = {
            let mut state = lock(&shared.state);
            if state.closed {
                (false, None)
            } else {
                state.subscriptions.push(Subscription {
                    id,
                    rule,
                    sink,
                    drops: DropLog::default(),
                });
                let owner = owner_of
                    .and_then(|name| state.owners.get(name))
                    .and_then(|watch| watch.owner.clone());
                (true, owner)
            }
        };
        let result = if registered {
            self.call(
                bus_method("AddMatch", vec![Value::Str(rule_string)]),
                BUS_CALL_TIMEOUT,
            )
            .map(|_| ())
        } else {
            Err(DbusError::Disconnected)
        };
        if result.is_err() {
            shared.remove_subscription(id);
            if let Some(name) = &watched {
                shared.release_owner_watch(name);
            }
        }
        result.map(|()| (id, owner))
    }
}
