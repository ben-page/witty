//! Claude Code's hooks: `SessionStart` names the session and its transcript, Bash tool hooks are
//! activity while no transcript is watched.

use witty_core::{ActivityEvent, ActivityKey, AgentOutput, AgentSessionId, CommandOutcome};

use super::super::hooks::{HookPayload, parse_hook};
use super::super::is_safe_session_id;
use super::super::transcript::exit_code;
use super::ClaudeMonitor;

impl ClaudeMonitor {
    pub(super) fn on_hook(&mut self, json: &[u8], out: &mut Vec<AgentOutput>) {
        let Some(h) = parse_hook(json) else {
            return;
        };
        match h.event.as_str() {
            "SessionStart" => self.on_session_start(h, out),
            "PreToolUse" | "PostToolUse" | "PostToolUseFailure" => {
                if self.watched.is_none()
                    && let Some(ev) = hook_activity(h)
                {
                    out.push(AgentOutput::Activity(ev));
                }
            }
            _ => {}
        }
    }

    fn on_session_start(&mut self, h: HookPayload, out: &mut Vec<AgentOutput>) {
        let Some(id) = h
            .session_id
            .filter(|s| is_safe_session_id(s))
            .and_then(|s| AgentSessionId::new(&s).ok())
        else {
            return;
        };
        if self.session.as_ref() != Some(&id) {
            self.switch_session(id, out);
        }
        if let Some(path) = h.transcript_path {
            self.watch_transcript(&path, out);
            self.out_of_reach = !self.finds_watched();
        }
    }
}

/// A Bash tool hook as an activity event.
fn hook_activity(h: HookPayload) -> Option<ActivityEvent> {
    if h.tool_name.as_deref() != Some("Bash") {
        return None;
    }
    let key = ActivityKey::new(h.tool_use_id.as_deref()?).ok()?;
    Some(match h.event.as_str() {
        "PreToolUse" => ActivityEvent::CommandStarted {
            key,
            command: h.command.unwrap_or_default(),
            at_unix_ms: None,
        },
        "PostToolUse" => ActivityEvent::CommandFinished {
            key,
            outcome: CommandOutcome::Passed,
            output: String::new(),
            at_unix_ms: None,
        },
        _ => {
            let error = h.error.unwrap_or_default();
            ActivityEvent::CommandFinished {
                key,
                outcome: if h.interrupted {
                    CommandOutcome::Interrupted
                } else {
                    CommandOutcome::Failed {
                        exit: exit_code(&error),
                    }
                },
                output: error,
                at_unix_ms: None,
            }
        }
    })
}
