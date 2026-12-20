//! The native hook subset shared by the hook client and the terminal monitor.
use super::{AntigravityAdapter, uuid};
use serde_json::{Value, json};
use witty_core::{AgentIntegration, GlobalIntegration, IntegrationError};

pub(super) fn parse(bytes: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let event = v["hookEventName"].as_str()?;
    let id = v["conversationId"].as_str()?;
    let root = v["rootConversationId"].as_str()?;
    if !uuid(id) || !uuid(root) {
        return None;
    }
    let mut out = json!({"hookEventName":event,"conversationId":id,"rootConversationId":root});
    // At most two text fields per event, well below the 64 KiB socket line even
    // when JSON needs six bytes per character. Never truncate identifiers.
    let cut = |s: &str| s.chars().take(4096).collect::<String>();
    match event {
        "SessionStart" => {}
        "Stop" => {
            out["fullyIdle"] = json!(v["fullyIdle"].as_bool()?);
            out["terminationReason"] = json!(cut(v["terminationReason"].as_str()?));
        }
        "PreToolUse" | "PostToolUse" => {
            let tool = &v["toolCall"];
            if tool["name"] != "run_command" {
                return None;
            }
            let key = witty_core::ActivityKey::new(tool["id"].as_str()?).ok()?;
            out["toolCall"] = json!({"name":"run_command","id":key.as_str()});
            if event == "PreToolUse" {
                out["toolCall"]["args"] =
                    json!({"CommandLine":cut(tool["args"]["CommandLine"].as_str()?)});
            } else {
                out["result"] = json!(cut(v["result"].as_str().unwrap_or_default()));
                let error = match v.get("error") {
                    Some(value) => value.as_str()?,
                    None => "",
                };
                out["error"] = json!(cut(error));
            }
        }
        _ => return None,
    }
    Some(out)
}

impl AgentIntegration for AntigravityAdapter {
    fn reduce_hook(&self, payload: &[u8]) -> Option<Vec<u8>> {
        serde_json::to_vec(&parse(payload)?).ok()
    }

    fn global_integration(&self) -> Option<GlobalIntegration> {
        None
    }
    fn integration_present(&self, _: Option<&[u8]>) -> bool {
        false
    }
    fn apply_integration(&self, _: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        Err(IntegrationError::Unsupported("no hook settings".into()))
    }
}
