//! Native hooks.json maps names to event lists. Only tool events have matcher groups.
use serde_json::{Value, json};
use witty_core::{AgentAdapter, AgentIntegration, GlobalIntegration, IntegrationError};

use super::{AntigravityAdapter, hooks};
use crate::hook_settings::{HOOK_MARKER, guarded_hook_command};

const GROUP: &str = "witty";

fn addition(adapter: &AntigravityAdapter) -> Option<Value> {
    let mut argv = adapter.hook_command.clone();
    if argv.is_empty() {
        return None;
    }
    argv.push(adapter.id().to_string());
    let handler = json!({"type":"command","command":guarded_hook_command(&argv)?});
    let tool = json!({"matcher":"^run_command$","hooks":[handler]});
    Some(json!({GROUP:{
        "SessionStart":[handler],
        "PreToolUse":[tool],
        "PostToolUse":[tool],
        "Stop":[handler],
    }}))
}

fn unsupported() -> IntegrationError {
    IntegrationError::Unsupported("expected native Antigravity hook groups".into())
}

fn ours(handler: &Value) -> bool {
    handler["command"]
        .as_str()
        .is_some_and(|cmd| cmd.starts_with("sh -c ") && cmd.ends_with(&format!("'{HOOK_MARKER}'")))
}

// Remove only marked handlers from our named group. Keep a shared matcher and
// all user handlers in their original order, even when moving a stale command.
fn merge_event(entries: &mut Vec<Value>, wanted: &Value) -> Result<(), IntegrationError> {
    let mut keep = Vec::new();
    for mut entry in entries.drain(..) {
        if !entry.is_object() {
            return Err(unsupported());
        }
        if wanted.get("hooks").is_some() {
            let handlers = entry["hooks"].as_array_mut().ok_or_else(unsupported)?;
            let before = handlers.len();
            handlers.retain(|h| !ours(h));
            if before > 0 && handlers.is_empty() {
                continue;
            }
        } else if ours(&entry) {
            continue;
        }
        keep.push(entry);
    }
    keep.push(wanted.clone());
    *entries = keep;
    Ok(())
}

fn merge(current: Option<&[u8]>, addition: &Value) -> Result<Option<Vec<u8>>, IntegrationError> {
    let mut root: Value = match current {
        None => json!({}),
        Some(bytes) => serde_json::from_slice(bytes)
            .map_err(|e| IntegrationError::Unparsable(e.to_string()))?,
    };
    let groups = root.as_object_mut().ok_or_else(unsupported)?;
    if !groups.values().all(Value::is_object) {
        return Err(unsupported());
    }
    let group = groups.entry(GROUP).or_insert_with(|| json!({}));
    if group.get("enabled").is_some_and(|v| v != true) {
        return Err(IntegrationError::Unsupported(
            "the witty hook group is disabled or invalid".into(),
        ));
    }
    let before = group.clone();
    let events = group.as_object_mut().ok_or_else(unsupported)?;
    for (name, expected) in addition[GROUP].as_object().ok_or_else(unsupported)? {
        let entries = events
            .entry(name)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(unsupported)?;
        merge_event(entries, &expected[0])?;
    }
    if *group == before {
        return Ok(None);
    }
    Ok(Some(format!("{root:#}\n").into_bytes()))
}

impl AgentIntegration for AntigravityAdapter {
    fn reduce_hook(&self, payload: &[u8]) -> Option<Vec<u8>> {
        serde_json::to_vec(&hooks::parse(payload)?).ok()
    }

    fn global_integration(&self) -> Option<GlobalIntegration> {
        let path = self.home.as_ref()?.join("config/hooks.json");
        Some(GlobalIntegration {
            path: path.to_str()?.into(),
            addition: format!("{:#}", addition(self)?),
            summary: "Add hooks to show Antigravity commands and resume conversations.".into(),
        })
    }

    fn integration_present(&self, current: Option<&[u8]>) -> bool {
        addition(self).is_some_and(|block| matches!(merge(current, &block), Ok(None)))
    }

    fn apply_integration(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        let block = addition(self)
            .ok_or_else(|| IntegrationError::Unsupported("no hook command".into()))?;
        Ok(merge(current, &block)?.unwrap_or_else(|| current.unwrap_or_default().to_vec()))
    }
}
