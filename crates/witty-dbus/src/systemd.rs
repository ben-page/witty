//! systemd's user manager (`org.freedesktop.systemd1`): asking it for a transient scope, and reading what a scope
//! should copy from the caller's unit.
//!
//! Every function blocks the calling thread and waits at most its `timeout` in all.

use std::time::{Duration, Instant};

use crate::bus::first_u32;
use crate::conn::bus_method;
use crate::object::PROPERTIES_INTERFACE;
use crate::proxy::{Proxy, strings_in};
use crate::{Connection, DbusError, Signature, Value};

/// systemd's bus name.
const NAME: &str = "org.freedesktop.systemd1";
/// The manager object.
const PATH: &str = "/org/freedesktop/systemd1";
/// The manager interface.
const MANAGER: &str = "org.freedesktop.systemd1.Manager";
/// The interface every unit object has.
const UNIT: &str = "org.freedesktop.systemd1.Unit";
/// The property that names the units whose stop or restart also stops this one.
const PART_OF: &str = "PartOf";
/// The property that names the units this one starts with and cannot run without: it stops when one of them does.
const BINDS_TO: &str = "BindsTo";
/// How long systemd waits for a stopping scope's processes before it kills them, in microseconds: what desktop
/// application units have.
const STOP_TIMEOUT_USEC: u64 = 10_000_000;

/// A transient scope to ask systemd for.
#[derive(Debug, Clone, Copy)]
pub struct ScopeRequest<'a> {
    /// The unit's name, ending in `.scope`.
    pub name: &'a str,
    /// The unit's description.
    pub description: &'a str,
    /// The process to move into the scope.
    pub pid: u32,
    /// The units whose stop or restart also stops the scope; empty for none.
    pub part_of: &'a [String],
}

/// Asks systemd for the scope `r` describes. The reply does not mean the process has moved.
///
/// The scope is asked for with `OOMPolicy=continue`, so a memory kill in it does not stop it. A systemd that has no
/// such property for scopes refuses the call, so any error reply is followed by one more try without it.
///
/// # Errors
/// What [`Connection::call`] returns: [`DbusError::Remote`] when the second try is refused too,
/// [`DbusError::Timeout`] when the two have not both answered in `timeout`.
pub fn start_scope(
    c: &Connection,
    r: &ScopeRequest<'_>,
    timeout: Duration,
) -> Result<(), DbusError> {
    let deadline = Instant::now() + timeout;
    let start = |oom_policy: bool| {
        let left = deadline.saturating_duration_since(Instant::now());
        manager(left).call(
            c,
            "StartTransientUnit",
            "ssa(sv)a(sa(sv))",
            vec![
                Value::Str(r.name.to_owned()),
                // The job mode: refuse rather than replace a queued job.
                Value::Str("fail".to_owned()),
                Value::Array(Signature::fixed("(sv)"), properties(r, oom_policy)),
                // No auxiliary units.
                Value::Array(Signature::fixed("(sa(sv))"), Vec::new()),
            ],
        )
    };
    match start(true) {
        Err(DbusError::Remote { name, message }) => {
            tracing::debug!(
                name,
                message,
                "asking for the scope again without OOMPolicy"
            );
            start(false)
        }
        first => first,
    }
    .map(drop)
}

/// The units whose stop also stops the unit the process `pid` runs in, each once: its `PartOf` and its `BindsTo`.
///
/// # Errors
/// What [`Connection::call`] returns (systemd answers an error for a process in no unit);
/// [`DbusError::Malformed`] for a reply of another shape.
pub fn unit_stops_with(
    c: &Connection,
    pid: u32,
    timeout: Duration,
) -> Result<Vec<String>, DbusError> {
    let deadline = Instant::now() + timeout;
    let reply = manager(timeout).call(c, "GetUnitByPID", "u", vec![Value::U32(pid)])?;
    let Some(Value::Path(unit)) = reply.body.first() else {
        return Err(DbusError::Malformed(
            "a GetUnitByPID reply without its path",
        ));
    };
    let mut units = Vec::new();
    for property in [PART_OF, BINDS_TO] {
        let left = deadline.saturating_duration_since(Instant::now());
        for other in unit_list(c, unit, property, left)? {
            if !units.contains(&other) {
                units.push(other);
            }
        }
    }
    Ok(units)
}

/// The `property` of the unit object at `path`, which is a list of units.
fn unit_list(
    c: &Connection,
    path: &str,
    property: &str,
    timeout: Duration,
) -> Result<Vec<String>, DbusError> {
    let properties = Proxy {
        destination: NAME,
        path,
        interface: PROPERTIES_INTERFACE,
        timeout,
    };
    let reply = properties.call(
        c,
        "Get",
        "ss",
        vec![Value::Str(UNIT.to_owned()), Value::Str(property.to_owned())],
    )?;
    let what = "a unit property that is not a list of strings";
    match reply.body.first() {
        Some(Value::Variant(value)) => strings_in(Some(value), what),
        _ => Err(DbusError::Malformed(what)),
    }
}

/// The pid the bus sees for this connection's process. It differs from the process's own when they are in different
/// pid namespaces.
///
/// # Errors
/// What [`Connection::call`] returns; [`DbusError::Malformed`] for a reply that is not a `u32`.
pub fn pid_on_bus(c: &Connection, timeout: Duration) -> Result<u32, DbusError> {
    let call = bus_method(
        "GetConnectionUnixProcessID",
        vec![Value::Str(c.unique_name().to_owned())],
    );
    first_u32(&c.call(call, timeout)?)
}

/// Calls to systemd's manager, each waiting at most `timeout`.
fn manager(timeout: Duration) -> Proxy<'static> {
    Proxy {
        destination: NAME,
        path: PATH,
        interface: MANAGER,
        timeout,
    }
}

/// The scope's properties, as `a(sv)` elements.
fn properties(r: &ScopeRequest<'_>, oom_policy: bool) -> Vec<Value> {
    let text = |s: &str| Value::Str(s.to_owned());
    let mut properties = vec![
        (
            "PIDs",
            Value::Array(Signature::fixed("u"), vec![Value::U32(r.pid)]),
        ),
        ("Description", text(r.description)),
        // Unload the unit when it ends, also after a failure.
        ("CollectMode", text("inactive-or-failed")),
        ("TimeoutStopUSec", Value::U64(STOP_TIMEOUT_USEC)),
    ];
    if oom_policy {
        properties.push(("OOMPolicy", text("continue")));
    }
    if !r.part_of.is_empty() {
        let units = r.part_of.iter().map(|u| text(u)).collect();
        properties.push((PART_OF, Value::Array(Signature::fixed("s"), units)));
    }
    properties
        .into_iter()
        .map(|(name, value)| Value::Struct(vec![text(name), Value::Variant(Box::new(value))]))
        .collect()
}

#[cfg(test)]
mod tests;
