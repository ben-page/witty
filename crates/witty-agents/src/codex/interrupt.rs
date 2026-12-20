//! Codex 0.179.0 reports cancelled `exec_command` calls as response items.
//! Keep candidates for just the current turn until its abort confirms the cause.

use serde_json::Value;
use witty_core::{ActivityEvent, ActivityKey, CommandOutcome};

use crate::MAX_COMMAND_TEXT_CHARS;

const MAX_CALLS: usize = 64;

struct Call {
    key: ActivityKey,
    command: String,
    cancellation: Option<(String, u64)>,
}

pub(super) struct Turn {
    id: ActivityKey,
    calls: Vec<Call>,
}

impl Turn {
    pub(super) fn start(p: &Value) -> Option<Self> {
        Some(Self {
            id: ActivityKey::new(p["turn_id"].as_str()?).ok()?,
            calls: Vec::new(),
        })
    }

    pub(super) fn response(&mut self, p: &Value) {
        let Some(id) = p["call_id"].as_str() else {
            return;
        };
        match p["type"].as_str() {
            Some("function_call") if p["name"] == "exec_command" && p["namespace"].is_null() => {
                if self.calls.len() < MAX_CALLS
                    && !self.calls.iter().any(|c| c.key.as_str() == id)
                    && let Ok(key) = ActivityKey::new(id)
                    && let Some(args) = p["arguments"].as_str()
                    && let Ok(args) = serde_json::from_str::<Value>(args)
                    && let Some(cmd) = args["cmd"].as_str()
                {
                    self.calls.push(Call {
                        key,
                        command: cmd.chars().take(MAX_COMMAND_TEXT_CHARS).collect(),
                        cancellation: None,
                    });
                }
            }
            Some("function_call_output") => {
                let Some(i) = self.calls.iter().position(|c| c.key.as_str() == id) else {
                    return;
                };
                if let Some(text) = p["output"].as_str()
                    && let Some(ms) = cancellation_ms(text)
                {
                    self.calls[i].cancellation = Some((text.to_owned(), ms));
                } else {
                    self.calls.remove(i);
                }
            }
            _ => {}
        }
    }

    pub(super) fn completed(&mut self, p: &Value) {
        if p["turn_id"] == self.id.as_str() {
            self.calls.retain(|c| p["item"]["id"] != c.key.as_str());
        }
    }

    pub(super) fn abort(self, p: &Value, events: &mut Vec<ActivityEvent>) {
        if p["turn_id"] != self.id.as_str() || p["reason"] != "interrupted" {
            return;
        }
        let Some(end) = p["completed_at"].as_u64().and_then(|s| s.checked_mul(1000)) else {
            return;
        };
        for Call {
            key,
            command,
            cancellation,
        } in self.calls
        {
            if let Some((output, elapsed)) = cancellation
                && let Some(start) = end.checked_sub(elapsed)
            {
                events.push(ActivityEvent::CommandStarted {
                    key: key.clone(),
                    command,
                    at_unix_ms: Some(start),
                });
                events.push(ActivityEvent::CommandFinished {
                    key,
                    outcome: CommandOutcome::Interrupted,
                    output,
                    at_unix_ms: Some(end),
                });
            }
        }
    }
}

// Match AbortedToolOutput::exec_command in full. An ordinary response
// includes an exit header and Output:, even if a program prints this text.
fn cancellation_ms(text: &str) -> Option<u64> {
    let (seconds, tenths) = text
        .strip_prefix("Wall time: ")?
        .strip_suffix(" seconds\naborted by user")?
        .split_once('.')?;
    let [digit @ b'0'..=b'9'] = tenths.as_bytes() else {
        return None;
    };
    if seconds.len() > 1 && seconds.starts_with('0') || !seconds.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    seconds
        .parse::<u64>()
        .ok()?
        .checked_mul(1000)?
        .checked_add(u64::from(digit - b'0') * 100)
}
