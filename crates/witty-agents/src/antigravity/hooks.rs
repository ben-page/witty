//! The native hook subset shared by the hook client and the terminal monitor.
use super::{AntigravityAdapter, uuid};
use serde_json::{Value, json};
use witty_core::{AgentIntegration, GlobalIntegration, IntegrationError};

pub(super) fn parse(bytes: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(bytes).ok()?;
    let event = v["hookEventName"].as_str()?;
    let id = v["conversationId"].as_str()?;
    let root = v["rootConversationId"].as_str()?;
    if !uuid(id)
        || !uuid(root)
        || !matches!(
            event,
            "SessionStart" | "PreToolUse" | "PostToolUse" | "Stop"
        )
    {
        return None;
    }
    Some(json!({"hookEventName":event,"conversationId":id,"rootConversationId":root}))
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
