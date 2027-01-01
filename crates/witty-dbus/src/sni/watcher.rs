//! The item's side of the `StatusNotifierWatcher`: asking whether a host shows items, and registering the item
//! again when the watcher's name gets a new owner.

use std::sync::Mutex;

use crossbeam_channel::{Receiver, select};

use super::{HOST_REGISTERED, WATCHER, WATCHER_NAME, WATCHER_PATH, WATCHER_PROPERTIES};
use crate::bus::{OwnerChange, changes};
use crate::rule::owner_rule;
use crate::sync::lock;
use crate::{Connection, DbusError, MatchRule, Value, name_has_owner};

/// Whether a tray host is present: a `StatusNotifierWatcher` owns its name and says a host (a panel that shows
/// items) has registered with it (`IsStatusNotifierHostRegistered`). Blocks for its bus calls (up to 5 s each
/// against a hung peer).
///
/// # Errors
/// What [`Connection::call`] returns (a watcher that does not answer the property among them);
/// [`DbusError::Malformed`] for a reply that is not a boolean.
pub fn tray_host_present(c: &Connection) -> Result<bool, DbusError> {
    if !name_has_owner(c, WATCHER_NAME)? {
        return Ok(false);
    }
    let reply = WATCHER_PROPERTIES.call(
        c,
        "Get",
        "ss",
        vec![
            Value::Str(WATCHER_NAME.to_owned()),
            Value::Str(HOST_REGISTERED.to_owned()),
        ],
    )?;
    match reply.body.first() {
        Some(Value::Variant(v)) => match **v {
            Value::Bool(b) => Ok(b),
            _ => Err(DbusError::Malformed(
                "a host-registered property that is not a boolean",
            )),
        },
        _ => Err(DbusError::Malformed("a property reply without its variant")),
    }
}

/// A channel that gets a `()` whenever the answer of [`tray_host_present`] may have changed: the watcher's name got
/// or lost its owner, or the watcher says that a host came or went. One `()` can stand for several changes. It closes
/// when the connection ends. Blocks for its bus calls.
///
/// # Errors
/// What [`Connection::signals`] returns.
pub fn tray_host_changes(c: &Connection) -> Result<Receiver<()>, DbusError> {
    let from_watcher = |member: &str| {
        MatchRule::new()
            .sender(WATCHER_NAME)
            .path(WATCHER_PATH)
            .interface(WATCHER_NAME)
            .member(member)
    };
    changes(
        c,
        [
            owner_rule(WATCHER_NAME),
            from_watcher("StatusNotifierHostRegistered"),
            from_watcher("StatusNotifierHostUnregistered"),
        ],
    )
}

/// Registers the item `name` with the watcher. A failure is not an error: no tray host runs yet, and the item
/// registers when one appears.
pub(super) fn register(c: &Connection, name: &str) {
    match WATCHER.call(
        c,
        "RegisterStatusNotifierItem",
        "s",
        vec![Value::Str(name.to_owned())],
    ) {
        Ok(_) => tracing::debug!(name, "registered the tray item with the watcher"),
        Err(e) => tracing::debug!(error = %e, "no StatusNotifierWatcher took the tray item yet"),
    }
}

/// Registers the item `name` with the watcher when the item is shown. Called when the watcher's name gets a new
/// owner.
pub(super) fn watcher_appeared(c: &Connection, name: &str, shown: &Mutex<bool>) {
    let shown = lock(shown);
    if *shown {
        register(c, name);
    }
}

/// The watching thread: registers again each time the watcher's name gets a new owner, until `stop` is dropped
/// or the connection ends.
pub(super) fn watch_the_watcher(
    c: &Connection,
    name: &str,
    shown: &Mutex<bool>,
    changes: &Receiver<OwnerChange>,
    stop: &Receiver<()>,
) {
    loop {
        select! {
            recv(changes) -> change => match change {
                Ok((_, Some(_))) => watcher_appeared(c, name, shown),
                Ok((_, None)) => tracing::debug!("the StatusNotifierWatcher went away"),
                Err(_) => return,
            },
            recv(stop) -> _ => return,
        }
    }
}
