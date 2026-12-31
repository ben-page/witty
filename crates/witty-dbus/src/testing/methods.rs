//! What the fake bus does with a message from a client: the bus's own methods, or routing.

use super::BusInner;
use crate::object::error_name;
use crate::rule::BUS_NAME;
use crate::sync::lock;
use crate::{Message, MessageType, Signature, Value};

impl BusInner {
    /// A message from client `sender`: to the bus, to one client, or broadcast.
    pub(super) fn handle(&self, sender: &str, mut msg: Message) {
        msg.sender = Some(sender.to_owned());
        match msg.destination.clone() {
            Some(dest) if dest == BUS_NAME => {
                lock(&self.state).log.push(msg.clone());
                self.bus_method(sender, &msg);
            }
            Some(dest) => {
                if !self.route(&msg, Some(&dest)) && msg.kind == MessageType::MethodCall {
                    self.error(
                        &msg,
                        sender,
                        "org.freedesktop.DBus.Error.ServiceUnknown",
                        "no such name",
                    );
                }
            }
            None if msg.kind == MessageType::Signal => {
                self.route(&msg, None);
            }
            None => {
                lock(&self.state).log.push(msg);
            }
        }
    }

    fn bus_method(&self, sender: &str, msg: &Message) {
        let arg = match msg.body.first() {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        match msg.member.as_deref() {
            Some("RequestName") => {
                let code = {
                    let mut state = lock(&self.state);
                    match state.names.get(&arg) {
                        Some(owner) if owner == sender => 4,
                        Some(_) => 3,
                        None => {
                            state.names.insert(arg.clone(), sender.to_owned());
                            1
                        }
                    }
                };
                if code == 1 {
                    self.owner_changed(&arg, "", sender);
                    self.name_signal("NameAcquired", &arg, sender);
                }
                self.reply(msg, sender, vec![Value::U32(code)], "u");
            }
            Some("ReleaseName") => {
                let code = {
                    let mut state = lock(&self.state);
                    match state.names.get(&arg) {
                        Some(owner) if owner == sender => {
                            state.names.remove(&arg);
                            1
                        }
                        Some(_) => 3,
                        None => 2,
                    }
                };
                if code == 1 {
                    self.owner_changed(&arg, sender, "");
                    self.name_signal("NameLost", &arg, sender);
                }
                self.reply(msg, sender, vec![Value::U32(code)], "u");
            }
            Some("NameHasOwner") => {
                let owned = {
                    let state = lock(&self.state);
                    state.clients.contains_key(&arg) || state.names.contains_key(&arg)
                };
                self.reply(msg, sender, vec![Value::Bool(owned)], "b");
            }
            Some("GetNameOwner") => {
                let owner = {
                    let state = lock(&self.state);
                    if state.clients.contains_key(&arg) {
                        Some(arg.clone())
                    } else {
                        state.names.get(&arg).cloned()
                    }
                };
                match owner {
                    Some(o) => self.reply(msg, sender, vec![Value::Str(o)], "s"),
                    None => self.error(
                        msg,
                        sender,
                        "org.freedesktop.DBus.Error.NameHasNoOwner",
                        "no owner",
                    ),
                }
            }
            Some("GetConnectionUnixProcessID") => self.connection_pid(sender, msg, &arg),
            Some("ListActivatableNames") => {
                let names = std::iter::once(BUS_NAME.to_owned())
                    .chain(lock(&self.state).activatable.iter().cloned())
                    .map(Value::Str)
                    .collect();
                self.reply(
                    msg,
                    sender,
                    vec![Value::Array(
                        Signature::parse("s").expect("a fixed signature"),
                        names,
                    )],
                    "as",
                );
            }
            Some("AddMatch") if std::mem::take(&mut lock(&self.state).refuse_next_match) => {
                self.error(msg, sender, error_name::FAILED, "refused AddMatch");
            }
            Some("AddMatch" | "RemoveMatch") => self.reply(msg, sender, vec![], ""),
            Some("Hello") => self.error(msg, sender, error_name::FAILED, "already said Hello"),
            _ => self.error(
                msg,
                sender,
                error_name::UNKNOWN_METHOD,
                "not on the fake bus",
            ),
        }
    }

    /// The pid of the connection named `name`: every client is this process, unless a test says otherwise.
    fn connection_pid(&self, sender: &str, msg: &Message, name: &str) {
        let pid = {
            let state = lock(&self.state);
            let known = state.clients.contains_key(name) || state.names.contains_key(name);
            known.then(|| state.connection_pid.unwrap_or_else(std::process::id))
        };
        match pid {
            Some(pid) => self.reply(msg, sender, vec![Value::U32(pid)], "u"),
            None => self.error(
                msg,
                sender,
                "org.freedesktop.DBus.Error.NameHasNoOwner",
                "no owner",
            ),
        }
    }
}
