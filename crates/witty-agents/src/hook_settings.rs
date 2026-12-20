//! Guarded hook commands and JSON settings shared by agent adapters.

use serde_json::{Map, Value, json};
use witty_core::IntegrationError;

/// Every Witty hook command contains this text; it marks Witty's entries in a settings file.
pub(crate) const HOOK_MARKER: &str = "witty-server hook";

/// An adapter's hook events and optional matchers in registration order.
pub(crate) type HookEvents = &'static [(&'static str, Option<&'static str>)];

/// `s` as one shell word: as is when it needs no quoting, else single-quoted.
fn shell_word(s: &str) -> String {
    let plain = !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_./=:@%+,-".contains(&b));
    if plain {
        s.to_owned()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

/// `s` double-quoted for a POSIX shell.
fn double_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// The guarded hook command: it runs the hook client only inside Witty (`WITTY_HOOK_SOCKET` set)
/// and only while the executable exists, and always exits 0.
///
/// The global settings and a launch's `--settings` carry this same string: Claude runs a handler
/// defined at two settings levels once only when the entries are identical.
///
/// [`HOOK_MARKER`] is passed as the script's `$0`, so the command carries it whatever the
/// executable's path or name.
pub(crate) fn guarded_hook_command(hook_command: &[String]) -> Option<String> {
    let (exe, args) = hook_command.split_first()?;
    let exe = double_quoted(exe);
    let args: String = args.iter().fold(String::new(), |mut acc, a| {
        acc.push(' ');
        acc.push_str(&shell_word(a));
        acc
    });
    let script =
        format!(r#"[ -n "$WITTY_HOOK_SOCKET" ] && [ -x {exe} ] && exec {exe}{args}; exit 0"#);
    Some(format!(
        "sh -c '{}' {}",
        script.replace('\'', r"'\''"),
        shell_word(HOOK_MARKER)
    ))
}

/// Run `command` for each of `events`, or register no events when there is no command.
pub(crate) fn hooks_block(events: HookEvents, command: Option<&str>) -> Value {
    let mut hooks = Map::new();
    if let Some(command) = command {
        let entry = json!({"type": "command", "command": command, "async": true});
        for &(event, matcher) in events {
            let group = match matcher {
                Some(m) => json!({"matcher": m, "hooks": [entry.clone()]}),
                None => json!({"hooks": [entry.clone()]}),
            };
            hooks.insert(event.to_owned(), json!([group]));
        }
    }
    json!({ "hooks": hooks })
}

/// Parses a settings file; absent or blank is an empty object.
fn parse_settings(current: Option<&[u8]>) -> Result<Value, IntegrationError> {
    let root = match current {
        None => Value::Object(Map::new()),
        Some(b) if b.iter().all(u8::is_ascii_whitespace) => Value::Object(Map::new()),
        Some(b) => {
            serde_json::from_slice(b).map_err(|e| IntegrationError::Unparsable(e.to_string()))?
        }
    };
    if root.is_object() {
        Ok(root)
    } else {
        Err(IntegrationError::Unparsable("not a JSON object".to_owned()))
    }
}

/// A guarded handler carries the marker as the script's final argument.
/// Also recognise the older direct invocation. A user command that merely
/// quotes the marker (for example, a logger) must survive the merge.
fn is_witty_entry(h: &Value) -> bool {
    let Some(command) = command_of(h) else {
        return false;
    };
    if command.starts_with(r#"sh -c '[ -n "$WITTY_HOOK_SOCKET" ] && [ -x ""#)
        && command.ends_with("; exit 0' 'witty-server hook'")
    {
        return true;
    }
    command.strip_suffix(HOOK_MARKER).is_some_and(|dir| {
        dir.is_empty() || (dir.starts_with('/') && dir.ends_with('/') && shell_word(dir) == dir)
    })
}

fn command_of(h: &Value) -> Option<&str> {
    h.get("command").and_then(Value::as_str)
}

/// Brings one event's matcher groups up to date with Witty's `entry`; returns whether anything
/// changed.
///
/// The first Witty entry is kept if its command is exactly `entry`'s, else replaced by `entry` in
/// place; later Witty entries are dropped, and a group they leave empty goes too. With no Witty
/// entry, `add_groups` are appended. User entries and their order are never touched.
fn merge_event(existing: &mut Vec<Value>, entry: &Value, add_groups: &[Value]) -> bool {
    let command = command_of(entry);
    let mut seen = false;
    let mut changed = false;
    existing.retain_mut(|group| {
        let Some(hooks) = group.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = hooks.len();
        hooks.retain_mut(|h| {
            if !is_witty_entry(h) {
                return true;
            }
            if seen {
                changed = true;
                return false;
            }
            seen = true;
            if command_of(h) != command {
                *h = entry.clone();
                changed = true;
            }
            true
        });
        before == 0 || !hooks.is_empty()
    });
    if !seen {
        existing.extend(add_groups.iter().cloned());
        changed = true;
    }
    changed
}

/// Merges the settings block `addition` into `root`; returns whether anything changed.
fn merge_value(root: &mut Value, addition: &str) -> Result<bool, IntegrationError> {
    let add: Value = serde_json::from_str(addition)
        .map_err(|e| IntegrationError::Unsupported(format!("addition: {e}")))?;
    let Some(add_hooks) = add.get("hooks").and_then(Value::as_object) else {
        return Err(IntegrationError::Unsupported(
            "addition has no hooks".to_owned(),
        ));
    };
    let Some(obj) = root.as_object_mut() else {
        return Err(IntegrationError::Unparsable("not a JSON object".to_owned()));
    };
    let mut changed = !obj.contains_key("hooks");
    let Some(hooks) = obj
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
    else {
        return Err(IntegrationError::Unsupported(
            "`hooks` is not an object".to_owned(),
        ));
    };
    for (event, groups) in add_hooks {
        let groups = groups.as_array().map_or(&[][..], Vec::as_slice);
        let entry = groups
            .iter()
            .filter_map(|g| g.get("hooks").and_then(Value::as_array))
            .flatten()
            .find(|h| is_witty_entry(h));
        let Some(entry) = entry else {
            return Err(IntegrationError::Unsupported(format!(
                "addition `{event}` has no Witty hook"
            )));
        };
        match hooks.get_mut(event) {
            None => {
                hooks.insert(event.clone(), Value::Array(groups.to_vec()));
                changed = true;
            }
            Some(Value::Array(existing)) => changed |= merge_event(existing, entry, groups),
            Some(_) => {
                return Err(IntegrationError::Unsupported(format!(
                    "`hooks.{event}` is not an array"
                )));
            }
        }
    }
    Ok(changed)
}

/// Merges the settings block `addition` into the settings file `current` (`None`: absent).
///
/// For each event, Witty's entry (recognised by [`HOOK_MARKER`]) is kept when its command is
/// exactly the current one and replaced in place when it differs (a stale path); duplicates are
/// dropped; with none, Witty's matcher groups are appended after the user's. User entries and
/// their order are kept, so merging twice changes nothing. Key order is kept and the result is
/// pretty-printed with a 2-space indent and a trailing newline. Numbers are re-serialised: their
/// value is kept, not their text (`1.0e3` becomes `1000.0`).
///
/// # Errors
/// [`IntegrationError::Unparsable`] if `current` is not a JSON object;
/// [`IntegrationError::Unsupported`] if its `hooks`, or an event Witty uses, is not an object of
/// arrays, or `addition` is not a Witty settings block.
pub(crate) fn merge_hooks_json(
    current: Option<&[u8]>,
    addition: &str,
) -> Result<Vec<u8>, IntegrationError> {
    let mut root = parse_settings(current)?;
    merge_value(&mut root, addition)?;
    let mut out = serde_json::to_vec_pretty(&root)
        .map_err(|e| IntegrationError::Unsupported(e.to_string()))?;
    out.push(b'\n');
    Ok(out)
}

/// Whether the settings file `current` already holds `addition` exactly: every event runs
/// Witty's current hook command, with no stale or duplicate Witty entry (a merge would change
/// nothing).
pub(crate) fn hooks_present_json(current: Option<&[u8]>, addition: &str) -> bool {
    let Ok(mut root) = parse_settings(current) else {
        return false;
    };
    matches!(merge_value(&mut root, addition), Ok(false))
}

#[cfg(test)]
mod tests {
    use super::hooks_block;
    use serde_json::json;

    #[test]
    fn hooks_block_names_each_event_with_its_matcher() {
        let events = &[("SessionStart", None), ("PreToolUse", Some("Bash"))];
        assert_eq!(
            hooks_block(events, Some("x")),
            json!({
                "hooks": {
                    "SessionStart": [{
                        "hooks": [{"type": "command", "command": "x", "async": true}]
                    }],
                    "PreToolUse": [{
                        "matcher": "Bash",
                        "hooks": [{"type": "command", "command": "x", "async": true}]
                    }]
                }
            })
        );
    }
}
