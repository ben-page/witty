//! Only pair calls within the current root session. Keep the same duplicate window as the panel.
use std::collections::VecDeque;

use serde_json::Value;
use witty_core::{ActivityEvent, ActivityKey, AgentOutput, CommandOutcome, MAX_ENTRIES};

#[derive(Default)]
pub(super) struct Commands(VecDeque<Call>);

struct Call {
    key: ActivityKey,
    running: bool,
}

impl Call {
    fn finish(&mut self, outcome: CommandOutcome, output: String) -> AgentOutput {
        self.running = false;
        AgentOutput::Activity(ActivityEvent::CommandFinished {
            key: self.key.clone(),
            outcome,
            output,
            at_unix_ms: None,
        })
    }
}

impl Commands {
    pub(super) fn handle(&mut self, event: &Value) -> Vec<AgentOutput> {
        if event["hookEventName"] == "Stop" {
            if event["fullyIdle"] != true {
                return vec![];
            }
            let outcome = if event["terminationReason"] == "USER_CANCELED" {
                CommandOutcome::Interrupted
            } else {
                CommandOutcome::Failed { exit: None }
            };
            return self
                .0
                .iter_mut()
                .filter(|call| call.running)
                .map(|call| call.finish(outcome, String::new()))
                .collect();
        }
        let tool = &event["toolCall"];
        let Some(key) = tool["id"].as_str().and_then(|s| ActivityKey::new(s).ok()) else {
            return vec![];
        };
        let known = self.0.iter_mut().find(|call| call.key == key);
        match (event["hookEventName"].as_str(), known) {
            (Some("PreToolUse"), None) => {
                let Some(command) = tool["args"]["CommandLine"].as_str() else {
                    return vec![];
                };
                if self.0.len() == MAX_ENTRIES {
                    self.0.pop_front();
                }
                self.0.push_back(Call {
                    key: key.clone(),
                    running: true,
                });
                vec![AgentOutput::Activity(ActivityEvent::CommandStarted {
                    key,
                    command: command.into(),
                    at_unix_ms: None,
                })]
            }
            (Some("PostToolUse"), Some(call)) if call.running => {
                let (outcome, output) = result(event);
                vec![call.finish(outcome, output)]
            }
            _ => vec![],
        }
    }
}

// Parse only the first line. Output may itself contain a convincing-looking exit message.
fn result(event: &Value) -> (CommandOutcome, String) {
    let result = event["result"].as_str().unwrap_or_default();
    let error = event["error"].as_str().unwrap_or_default();
    let code = result
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("Command exited with code "))
        .and_then(|s| s.strip_suffix('.'))
        .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|s| s.parse::<i32>().ok());
    let outcome = match code {
        Some(0) if error.is_empty() => CommandOutcome::Passed,
        Some(0) | None => CommandOutcome::Failed { exit: None },
        exit => CommandOutcome::Failed { exit },
    };
    let output = if code.is_some() {
        result
            .split_once('\n')
            .map_or("", |(_, s)| s)
            .trim_start()
            .strip_prefix("Command output:\n")
            .unwrap_or_default()
    } else {
        result
    };
    let text = match (output.is_empty(), error.is_empty()) {
        (true, _) => error.into(),
        (_, true) => output.into(),
        _ => format!("{output}\n{error}"),
    };
    (outcome, text)
}
