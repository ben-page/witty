//! Completed commands in a Codex CLI rollout. A start is only emitted with
//! its finish, so a truncated file never leaves a running command behind.

use serde_json::Value;
use witty_core::{ActivityEvent, ActivityKey, AgentSessionId, CommandOutcome};

use super::interrupt::Turn;
use crate::{MAX_COMMAND_TEXT_CHARS, MAX_OUTPUT_BYTES, jsonl::JsonLines};

pub(super) struct Rollout {
    lines: JsonLines,
    thread: AgentSessionId,
    state: State,
}

#[derive(Default)]
struct State {
    active: bool,
    turn: Option<Turn>,
    // Turn boundaries from the current host chunk only.
    ended: Vec<ActivityKey>,
    /// Whether no turn runs, once a boundary said so.
    idle: Option<bool>,
    /// What `idle` became in the current host chunk, in order.
    idle_changes: Vec<bool>,
}

/// Most changes of `idle` told of one chunk. However many there were, the last three have a whole turn if the chunk had
/// one, and end as it did.
const MAX_IDLE_CHANGES: usize = 3;

impl Rollout {
    pub(super) fn new(thread: AgentSessionId) -> Self {
        Self {
            lines: JsonLines::default(),
            thread,
            state: State::default(),
        }
    }

    pub(super) fn active(&self) -> bool {
        self.state.active
    }

    pub(super) fn reset(&mut self) {
        self.lines.reset();
        self.state = State::default();
    }

    pub(super) fn ended_turns(&mut self) -> impl Iterator<Item = ActivityKey> {
        self.state.ended.drain(..)
    }

    /// Whether the thread does nothing, as that changed in the last chunk.
    pub(super) fn idle_changes(&self) -> &[bool] {
        let all = &self.state.idle_changes;
        &all[all.len().saturating_sub(MAX_IDLE_CHANGES)..]
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) -> Vec<ActivityEvent> {
        self.state.ended.clear();
        self.state.idle_changes.clear();
        let mut events = Vec::new();
        self.lines.feed(bytes, |line| {
            if let Ok(row) = serde_json::from_slice::<Value>(line) {
                self.state.line(&row, self.thread.as_str(), &mut events);
            }
        });
        events
    }
}

impl State {
    fn set_idle(&mut self, idle: bool) {
        if self.idle.replace(idle) != Some(idle) {
            self.idle_changes.push(idle);
        }
    }

    fn line(&mut self, row: &Value, id: &str, events: &mut Vec<ActivityEvent>) {
        let p = &row["payload"];
        match row["type"].as_str() {
            Some("session_meta") => {
                self.turn = None;
                self.active = p["id"] == id
                    && p.get("session_id").is_none_or(|s| s == id)
                    && p["parent_thread_id"].is_null()
                    && p["source"].get("subagent").is_none();
            }
            Some("response_item") if self.active => {
                if let Some(turn) = &mut self.turn {
                    turn.response(p);
                }
            }
            Some("event_msg") if self.active => match p["type"].as_str() {
                Some("task_started") => {
                    self.turn = Turn::start(p);
                    self.set_idle(false);
                }
                Some("task_complete" | "turn_aborted")
                    if p.get("thread_id").is_none_or(|s| s == id) =>
                {
                    self.set_idle(true);
                    if let Some(turn) = p["turn_id"].as_str().and_then(|s| ActivityKey::new(s).ok())
                    {
                        self.ended.push(turn);
                    }
                    if let Some(turn) = self.turn.take()
                        && p["type"] == "turn_aborted"
                    {
                        turn.abort(p, events);
                    }
                }
                Some("item_completed")
                    if p["thread_id"] == id && p["item"]["type"] == "CommandExecution" =>
                {
                    if let Some(turn) = &mut self.turn {
                        turn.completed(p);
                    }
                    if let Some(command) = completed(p) {
                        events.extend(command);
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn completed(p: &Value) -> Option<[ActivityEvent; 2]> {
    let item = &p["item"];
    let key = ActivityKey::new(item["id"].as_str()?).ok()?;
    let argv = item["command"].as_array()?;
    // The shell may receive positional arguments after the script.
    let [shell, flag, script, ..] = argv.as_slice() else {
        return None;
    };
    shell.as_str()?;
    if !matches!(flag.as_str()?, "-c" | "-lc" | "-Command") {
        return None;
    }
    let command = script
        .as_str()?
        .chars()
        .take(MAX_COMMAND_TEXT_CHARS)
        .collect();
    let exit = i32::try_from(item["exit_code"].as_i64()?).ok()?;
    let outcome = match item["status"].as_str()? {
        "completed" if exit == 0 => CommandOutcome::Passed,
        "failed" => CommandOutcome::Failed { exit: Some(exit) },
        _ => return None,
    };
    let output = item["aggregated_output"].as_str()?;
    let start = p["started_at_ms"].as_u64();
    let end = p["completed_at_ms"].as_u64()?;
    if start.is_some_and(|s| s > end) {
        return None;
    }
    Some([
        ActivityEvent::CommandStarted {
            key: key.clone(),
            command,
            at_unix_ms: start,
        },
        ActivityEvent::CommandFinished {
            key,
            outcome,
            output: output[..output.floor_char_boundary(MAX_OUTPUT_BYTES)].to_owned(),
            at_unix_ms: Some(end),
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use witty_core::{
        ActivityEvent::{CommandFinished, CommandStarted},
        CommandOutcome::*,
    };

    const ID: &str = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
    const OTHER: &str = "bbbb0003-bbbb-4bbb-8bbb-000000000003";
    const SAMPLE: &str = include_str!(
        "../../tests/fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-00-bbbb0002-bbbb-4bbb-8bbb-000000000002.jsonl"
    );
    const CHILD: &str = include_str!(
        "../../tests/fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-07-bbbb0003-bbbb-4bbb-8bbb-000000000003.jsonl"
    );

    fn replay(s: &str) -> Vec<ActivityEvent> {
        Rollout::new(AgentSessionId::new(ID).unwrap()).feed(s.as_bytes())
    }

    #[test]
    fn only_the_current_thread_can_finish_a_command() {
        let (meta, rest) = SAMPLE.split_once('\n').unwrap();
        let command = rest.lines().nth(1).unwrap();
        assert_eq!(replay(&format!("{meta}\n{command}\n")).len(), 2);
        let mismatched = meta.replace(
            &format!(r#""session_id":"{ID}""#),
            &format!(r#""session_id":"{OTHER}""#),
        );
        assert_eq!(
            replay(&format!("{mismatched}\n{rest}")),
            [] as [ActivityEvent; 0]
        );
        assert_eq!(replay(rest), [] as [ActivityEvent; 0]);
        assert_eq!(
            replay(&format!("{meta}\n{}\n", command.replace(ID, OTHER))),
            [] as [ActivityEvent; 0]
        );
        assert_eq!(
            replay(&format!("{}\n{rest}", meta.replace(ID, OTHER))),
            [] as [ActivityEvent; 0]
        );
        assert_eq!(replay(&CHILD.replace(OTHER, ID)), [] as [ActivityEvent; 0]);
        assert_eq!(
            replay(&format!("{meta}\n{CHILD}{rest}")),
            [] as [ActivityEvent; 0]
        );
    }

    /// A chunk can have many turns, as when a long file is read from its start.
    #[test]
    fn a_chunk_says_whether_the_thread_is_idle() {
        let (meta, _) = SAMPLE.split_once('\n').unwrap();
        let event = |kind: &str| {
            format!(
                "{}\n",
                serde_json::json!({"type":"event_msg","payload":{"type":kind,"turn_id":"t"}})
            )
        };
        let (start, end, stop) = (
            event("task_started"),
            event("task_complete"),
            event("turn_aborted"),
        );
        let mut rollout = Rollout::new(AgentSessionId::new(ID).unwrap());
        let mut told = |chunk: &str| {
            rollout.feed(chunk.as_bytes());
            rollout.idle_changes().to_vec()
        };
        let none: [bool; 0] = [];
        assert_eq!(told(&start), none, "the thread is not known yet");
        assert_eq!(told(&format!("{meta}\n")), none);
        assert_eq!(told(&start), [false]);
        assert_eq!(told(&start), none, "once");
        assert_eq!(told(&stop), [true]);
        assert_eq!(told(&format!("{start}{end}")), [false, true]);
        let turn = format!("{start}{end}");
        assert_eq!(told(&turn.repeat(9)), [true, false, true]);
        assert_eq!(told(&format!("{turn}{start}")), [false, true, false]);
        let other = end.replace(
            r#""turn_id""#,
            &format!(r#""thread_id":"{OTHER}","turn_id""#),
        );
        assert_eq!(told(&other), none, "another thread's");
        rollout.reset();
        rollout.feed(format!("{meta}\n{end}").as_bytes());
        assert_eq!(rollout.idle_changes(), [true]);
    }

    #[test]
    fn rollout_split_reset_and_oversize() {
        let mut expected = vec![];
        let mut start = 1_797_674_401_000;
        for (id, cmd, outcome, output) in [
            ("a", "pwd", Passed, "/work/project\n"),
            (
                "b",
                "ls /witty-example-nonexistent",
                Failed { exit: Some(2) },
                "Example missing\n",
            ),
            (
                "c",
                "sleep 600",
                Interrupted,
                "Wall time: 1.0 seconds\naborted by user",
            ),
        ] {
            let key = ActivityKey::new(id).unwrap();
            expected.push(CommandStarted {
                key: key.clone(),
                command: cmd.into(),
                at_unix_ms: Some(start),
            });
            expected.push(CommandFinished {
                key,
                outcome,
                output: output.into(),
                at_unix_ms: Some(start + 1_000),
            });
            start += 2_000;
        }
        for at in 0..=SAMPLE.len() {
            let (a, b) = SAMPLE.as_bytes().split_at(at);
            let mut rollout = Rollout::new(AgentSessionId::new(ID).unwrap());
            let mut events = rollout.feed(a);
            events.extend(rollout.feed(b));
            assert_eq!(events, expected, "split at {at}");
        }

        let mut rollout = Rollout::new(AgentSessionId::new(ID).unwrap());
        rollout.lines = JsonLines::new(512);
        let (meta, rest) = SAMPLE.split_once('\n').unwrap();
        let cmd = rest.lines().nth(1).unwrap();
        assert_eq!(
            rollout.feed(format!("{meta}\n{{broken\n{}", " ".repeat(513)).as_bytes()),
            [] as [ActivityEvent; 0]
        );
        assert_eq!(
            rollout.feed(format!("{cmd}\n{cmd}").as_bytes()),
            [] as [ActivityEvent; 0]
        );
        rollout.reset();
        assert_eq!(
            rollout.feed(format!("\n{rest}").as_bytes()),
            [] as [ActivityEvent; 0]
        );
        assert_eq!(rollout.feed(SAMPLE.as_bytes()), expected);
    }

    #[test]
    fn only_a_matched_aborted_call_is_interrupted() {
        assert_eq!(replay(SAMPLE).len(), 6);
        for changed in [
            SAMPLE.replace("exec_command", "other"),
            SAMPLE.replace(
                r#""name":"exec_command""#,
                r#""name":"exec_command","namespace":"other""#,
            ),
            SAMPLE.replace("1.0 seconds", "1.01 seconds"),
            SAMPLE.replace("Wall time", "Output: Wall time"),
            SAMPLE.replace("aborted by user", "aborted by user!"),
            SAMPLE.replace(r#""call_id":"c","output""#, r#""call_id":"x","output""#),
            SAMPLE.replace(
                r#""turn_id":"turn1","reason""#,
                r#""turn_id":"other","reason""#,
            ),
            SAMPLE.replace("interrupted", "replaced"),
            SAMPLE.replace("task_started", "task_complete"),
            SAMPLE.replace("1797674406", "18446744073709551615"),
        ] {
            assert_eq!(replay(&changed).len(), 4, "{changed}");
        }
        let normal = SAMPLE.replace(r#""exit_code":2"#, r#""exit_code":130"#);
        assert!(matches!(
            &replay(&normal)[3],
            CommandFinished {
                outcome: Failed { exit: Some(130) },
                ..
            }
        ));
    }

    #[test]
    fn a_completed_item_supersedes_an_abort_for_the_same_id() {
        let mut lines = SAMPLE.lines().collect::<Vec<_>>();
        let completed = lines[3].replace(r#""id":"b""#, r#""id":"c""#);
        lines.insert(6, &completed);
        let replayed = replay(&(lines.join("\n") + "\n"));
        assert_eq!(replayed.len(), 6);
        assert!(
            matches!(replayed.last(), Some(CommandFinished { key, outcome: Failed { exit: Some(2) }, .. }) if key.as_str() == "c")
        );
    }

    #[test]
    fn shell_argument_and_bounded_output_survive_replay() {
        let output = "ñ".repeat(crate::MAX_OUTPUT_BYTES / 2 + 1);
        let sample = SAMPLE
            .replace(r#""-lc","pwd""#, r#""-c","pwd","ignored""#)
            .replace("/work/project\\n", &output);
        let events = replay(&sample);
        assert!(matches!(&events[0], CommandStarted { command, .. } if command == "pwd"));
        assert!(
            matches!(&events[1], CommandFinished { output, .. } if output.len() == crate::MAX_OUTPUT_BYTES)
        );
    }
}
