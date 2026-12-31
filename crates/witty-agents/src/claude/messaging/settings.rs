//! What messages need in Claude Code's `settings.json`: the hook that waits, and the permission to use Witty's tools.

use serde_json::{Map, Value, json};
use witty_core::{IntegrationError, MCP_SERVER_NAME, MessagingSettings};

use crate::claude::ClaudeCodeAdapter;
use crate::hook_settings::{
    HookEvents, WAIT_ARG, guarded_hook_command, has_waiting_hook, merge_value, parse_settings,
    remove_waiting_hooks, settings_text, waiting_hooks_block,
};

/// The events after which a session is idle, so that something has to wait for it.
const EVENTS: HookEvents = &[("SessionStart", None), ("Stop", None)];

/// The tools of Witty's MCP server, each allowed by its own rule: a wildcard would allow tools the user was not shown.
const TOOLS: [&str; 4] = [
    "list_agents",
    "send_message",
    "reply_to_message",
    "read_messages",
];

const PERMISSIONS: &str = "permissions";
const ALLOW: &str = "allow";

/// The rules that allow [`TOOLS`].
fn rules() -> impl Iterator<Item = String> {
    TOOLS
        .iter()
        .map(|tool| format!("mcp__{MCP_SERVER_NAME}__{tool}"))
}

/// The exact text that the user is shown, for the hook command `hook_argv`.
pub(super) fn addition(hook_argv: &[String]) -> Option<String> {
    let mut argv = hook_argv.to_vec();
    argv.push(WAIT_ARG.to_owned());
    let mut block = waiting_hooks_block(EVENTS, &guarded_hook_command(&argv)?);
    block[PERMISSIONS] = json!({ ALLOW: rules().collect::<Vec<_>>() });
    Some(format!("{block:#}"))
}

fn unsupported(what: &str) -> IntegrationError {
    IntegrationError::Unsupported(what.to_owned())
}

/// The rules in `root` that allow something.
fn allowed(root: &Value) -> impl Iterator<Item = &str> {
    let allow = root.get(PERMISSIONS).and_then(|p| p.get(ALLOW));
    let allow = allow.and_then(Value::as_array);
    allow.into_iter().flatten().filter_map(Value::as_str)
}

/// Adds the rules that are missing, after the user's; whether there were any. The user's other lists stay as they are:
/// a `deny` or `ask` for one of the tools is stronger than these.
fn allow_tools(root: &mut Value) -> Result<bool, IntegrationError> {
    let missing: Vec<String> = rules().filter(|r| !allowed(root).any(|a| a == r)).collect();
    let root = root
        .as_object_mut()
        .ok_or_else(|| unsupported("not a JSON object"))?;
    let permissions = root
        .entry(PERMISSIONS)
        .or_insert_with(|| Value::Object(Map::new()))
        .as_object_mut()
        .ok_or_else(|| unsupported("`permissions` is not an object"))?;
    let allow = permissions
        .entry(ALLOW)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .ok_or_else(|| unsupported("`permissions.allow` is not an array"))?;
    let changed = !missing.is_empty();
    allow.extend(missing.into_iter().map(Value::String));
    Ok(changed)
}

/// Removes the rules for Witty's tools but those in `keep`, and what they leave empty.
fn forget_tools(root: &mut Value, keep: &[String]) {
    let Some(root) = root.as_object_mut() else {
        return;
    };
    let Some(permissions) = root.get_mut(PERMISSIONS).and_then(Value::as_object_mut) else {
        return;
    };
    let Some(allow) = permissions.get_mut(ALLOW).and_then(Value::as_array_mut) else {
        return;
    };
    let before = allow.len();
    allow.retain(|a| {
        let ours = |r: &str| rules().any(|ours| ours == r) && !keep.iter().any(|k| k == r);
        !a.as_str().is_some_and(ours)
    });
    if allow.len() == before || !allow.is_empty() {
        return;
    }
    permissions.shift_remove(ALLOW);
    if permissions.is_empty() {
        root.shift_remove(PERMISSIONS);
    }
}

impl ClaudeCodeAdapter {
    /// `current` with all that messages need, and whether that changed it.
    fn with_messages(&self, current: Option<&[u8]>) -> Result<(Value, bool), IntegrationError> {
        let addition = addition(&self.hook_argv).ok_or_else(|| unsupported("no hook command"))?;
        let mut root = parse_settings(current)?;
        let hooks = merge_value(&mut root, &addition)?;
        let rules = allow_tools(&mut root)?;
        Ok((root, hooks || rules))
    }
}

impl MessagingSettings for ClaudeCodeAdapter {
    fn add(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        match (self.with_messages(current)?, current) {
            // As it is, however the user wrote it.
            ((_, false), Some(current)) => Ok(current.to_vec()),
            ((root, _), _) => settings_text(&root),
        }
    }

    fn is_added(&self, current: Option<&[u8]>) -> bool {
        matches!(self.with_messages(current), Ok((_, false)))
    }

    fn users_rules(&self, current: Option<&[u8]>, known: &[String]) -> Vec<String> {
        let Ok(root) = parse_settings(current) else {
            return Vec::new();
        };
        let witty_was_here = has_waiting_hook(&root);
        rules()
            .filter(|r| allowed(&root).any(|a| a == r))
            .filter(|r| !witty_was_here || known.contains(r))
            .collect()
    }

    fn remove(&self, current: &[u8], keep: &[String]) -> Result<Vec<u8>, IntegrationError> {
        let mut root = parse_settings(Some(current))?;
        let before = root.clone();
        remove_waiting_hooks(&mut root);
        forget_tools(&mut root, keep);
        // As it is, however the user wrote it.
        if root == before {
            return Ok(current.to_vec());
        }
        settings_text(&root)
    }
}
