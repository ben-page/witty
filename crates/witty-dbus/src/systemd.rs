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
/// The target that is active while the user has a graphical session.
const GRAPHICAL_SESSION: &str = "graphical-session.target";
/// systemd's error for a unit that is not loaded, and so not active.
const NO_SUCH_UNIT: &str = "org.freedesktop.systemd1.NoSuchUnit";
/// How the scopes begin in which launchers and compositors put the programs they start: by systemd's convention for
/// desktop environments, and as niri names them after 26.04.
const LAUNCHED: [&str; 2] = ["app-", "niri-spawn-"];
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

/// The units whose stop should also stop a scope asked for by the process `pid`, each once: the `PartOf` and the
/// `BindsTo` of the unit it runs in.
///
/// Some compositors start each program in a scope that has neither, so it would outlive the session. For a process in
/// such a scope, told by its name, this is `graphical-session.target`, while that is active.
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
    if units.is_empty() {
        let left = || deadline.saturating_duration_since(Instant::now());
        if is_launched(&unit_text(c, unit, "Id", left())?) && is_active(c, GRAPHICAL_SESSION, left)?
        {
            units.push(GRAPHICAL_SESSION.to_owned());
        }
    }
    Ok(units)
}

/// Whether the unit named `id` is a scope that a launcher or a compositor made for a program it started.
///
/// The user's graphical session can be active while the same user is logged in over ssh or has services that linger, so
/// what is not clearly started from it is not tied to it. A login is in a `session-<n>.scope`, `systemd-run` names
/// its scopes `run-…`, tmux `tmux-spawn-…`, and a service says itself what it is part of.
fn is_launched(id: &str) -> bool {
    id.strip_suffix(".scope")
        .is_some_and(|name| LAUNCHED.iter().any(|start| name.starts_with(start)))
}

/// Whether the unit `name` is active. Each of the two calls waits at most what `left` then says.
fn is_active(c: &Connection, name: &str, left: impl Fn() -> Duration) -> Result<bool, DbusError> {
    let reply = match manager(left()).call(c, "GetUnit", "s", vec![Value::Str(name.to_owned())]) {
        Err(DbusError::Remote { name, .. }) if name == NO_SUCH_UNIT => return Ok(false),
        reply => reply?,
    };
    let Some(Value::Path(unit)) = reply.body.first() else {
        return Err(DbusError::Malformed("a GetUnit reply without its path"));
    };
    Ok(unit_text(c, unit, "ActiveState", left())? == "active")
}

/// The `property` of the unit object at `path`, which is a list of units.
fn unit_list(
    c: &Connection,
    path: &str,
    property: &str,
    timeout: Duration,
) -> Result<Vec<String>, DbusError> {
    let what = "a unit property that is not a list of strings";
    strings_in(Some(&unit_property(c, path, property, timeout)?), what)
}

/// The `property` of the unit object at `path`, which is a string.
fn unit_text(
    c: &Connection,
    path: &str,
    property: &str,
    timeout: Duration,
) -> Result<String, DbusError> {
    match unit_property(c, path, property, timeout)? {
        Value::Str(text) => Ok(text),
        _ => Err(DbusError::Malformed("a unit property that is not a string")),
    }
}

/// The `property` of the unit object at `path`.
fn unit_property(
    c: &Connection,
    path: &str,
    property: &str,
    timeout: Duration,
) -> Result<Value, DbusError> {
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
    match reply.body.into_iter().next() {
        Some(Value::Variant(value)) => Ok(*value),
        _ => Err(DbusError::Malformed("a property reply without its value")),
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
