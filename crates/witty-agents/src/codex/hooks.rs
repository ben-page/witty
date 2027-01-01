//! Codex 0.179.0 hooks. `PreToolUse` can announce a command before the rollout
//! arrives. `PostToolUse` has output but no exit status, even on failure.

use serde_json::{Value, json};
use std::collections::VecDeque;
use witty_core::{
    ActivityEvent, ActivityKey, AgentIntegration, AgentOutput, AgentSessionId, CommandOutcome,
    GlobalIntegration, IntegrationError,
};

use super::{CodexAdapter, Monitor, uuid};
use crate::hook_settings::{
    HookEvents, guarded_hook_command, hooks_block, hooks_present_json, merge_hooks_json,
};
use crate::{HOOK_LINE_MAX, MAX_COMMAND_TEXT_CHARS, MAX_OUTPUT_BYTES};

const EVENTS: HookEvents = &[
    ("SessionStart", None),
    ("PreToolUse", Some("Bash")),
    ("PostToolUse", Some("Bash")),
    ("Interrupt", None),
    ("Stop", None),
];

impl AgentIntegration for CodexAdapter {
    fn global_integration(&self) -> Option<GlobalIntegration> {
        let command = guarded_hook_command(&self.hook_argv)?;
        Some(GlobalIntegration {
            path: self.home.as_ref()?.join("hooks.json").to_str()?.to_owned(),
            addition: format!("{:#}", hooks_block(EVENTS, Some(&command))),
            summary: "Witty can add hooks to your Codex settings to show commands as they start. Review the hooks in Codex before they can run.".into(),
        })
    }

    fn integration_present(&self, current: Option<&[u8]>) -> bool {
        self.global_integration()
            .is_some_and(|g| hooks_present_json(current, &g.addition))
    }

    fn apply_integration(&self, current: Option<&[u8]>) -> Result<Vec<u8>, IntegrationError> {
        let g = self
            .global_integration()
            .ok_or_else(|| IntegrationError::Unsupported("no Codex hook settings".into()))?;
        merge_hooks_json(current, &g.addition)
    }

    fn reduce_hook(&self, payload: &[u8]) -> Option<Vec<u8>> {
        serde_json::to_vec(&reduced(payload)?).ok()
    }
}

// Leave room for the envelope, keys and JSON escaping (up to six bytes per
// character). Each event carries one of command and output.
const FIELD_CHARS: usize = HOOK_LINE_MAX / 8;

fn reduced(payload: &[u8]) -> Option<Value> {
    let v: Value = serde_json::from_slice(payload).ok()?;
    if [
        "agent_id",
        "agent_type",
        "parent_tool_use_id",
        "parent_thread_id",
    ]
    .iter()
    .any(|k| !v[*k].is_null())
        || v["review_only"] == true
        || v["tool_target_is_remote"] == true
    {
        return None;
    }
    let id = v["session_id"].as_str().filter(|s| uuid(s))?;
    let name = v["hook_event_name"].as_str()?;
    let mut out = json!({"hook_event_name":name,"session_id":id});
    if name == "SessionStart" {
        return Some(out);
    }
    let turn = ActivityKey::new(v["turn_id"].as_str()?).ok()?;
    out["turn_id"] = json!(turn.as_str());
    match name {
        "Stop" | "Interrupt" => {}
        "PreToolUse" | "PostToolUse" if v["tool_name"] == "Bash" => {
            let key = ActivityKey::new(v["tool_use_id"].as_str()?).ok()?;
            out["tool_name"] = json!("Bash");
            out["tool_use_id"] = json!(key.as_str());
            if name == "PreToolUse" {
                let command = v["tool_input"]["command"]
                    .as_str()?
                    .chars()
                    .take(MAX_COMMAND_TEXT_CHARS.min(FIELD_CHARS))
                    .collect::<String>();
                out["tool_input"] = json!({"command":command});
            } else {
                let output = v["tool_response"].as_str()?;
                out["tool_response"] = json!(
                    output[..output.floor_char_boundary(MAX_OUTPUT_BYTES)]
                        .chars()
                        .take(FIELD_CHARS)
                        .collect::<String>()
                );
            }
        }
        _ => return None,
    }
    Some(out)
}

impl Monitor {
    pub(super) fn on_hook(&mut self, bytes: &[u8], own_process: bool) -> Vec<AgentOutput> {
        // Validate socket input too. No hook can supply a file path.
        let Some(v) = reduced(bytes) else {
            return vec![];
        };
        let Some(id) = v["session_id"]
            .as_str()
            .and_then(|s| AgentSessionId::new(s).ok())
        else {
            return vec![];
        };
        if v["hook_event_name"] == "SessionStart" {
            return self.on_start(id, own_process);
        }
        if self.session.as_ref() != Some(&id) {
            return vec![];
        }
        let replaying = self.rollout.replaying();
        let mut out = self
            .hooks
            .event(&v, self.rollout.active(), replaying)
            .unwrap_or_default();
        if v["tool_name"] == "Bash" {
            self.rollout.retry(true, &mut out);
        }
        out
    }

    /// Session `id` started. It is this terminal's only if its own Codex CLI ran the hook: the server that several
    /// terminals share runs the hooks of all their threads with the environment of the terminal that started it. A
    /// session that the title gave stays.
    fn on_start(&mut self, id: AgentSessionId, own_process: bool) -> Vec<AgentOutput> {
        let mut out = vec![];
        let titled = self.session.is_some() && !self.hook_session;
        if own_process && self.local && !titled && self.session.as_ref() != Some(&id) {
            self.leave(&mut out);
            self.hook_session = true;
            self.select(id, None, &mut out);
        }
        out
    }
}

const MAX_CALLS: usize = 64;
// Give the file several polls to catch up after a terminal hook indication.
const GRACE_TICKS: u16 = 2;

#[derive(Default)]
pub(super) struct Hooks {
    pending: Vec<Call>,
    // Asynchronous hooks can arrive after the file, or out of order.
    finished: VecDeque<ActivityKey>,
    ended: VecDeque<ActivityKey>,
}

struct Call {
    turn: ActivityKey,
    key: ActivityKey,
    command: String,
    visible: bool,
    output: Option<String>,
    remaining: u16,
}

impl Call {
    fn start(&self) -> AgentOutput {
        AgentOutput::Activity(ActivityEvent::CommandStarted {
            key: self.key.clone(),
            command: self.command.clone(),
            at_unix_ms: None,
        })
    }
}

fn remember(keys: &mut VecDeque<ActivityKey>, key: ActivityKey) {
    if keys.len() == MAX_CALLS {
        keys.pop_front();
    }
    keys.push_back(key);
}

impl Hooks {
    fn event(&mut self, v: &Value, active: bool, replaying: bool) -> Option<Vec<AgentOutput>> {
        let turn = ActivityKey::new(v["turn_id"].as_str()?).ok()?;
        if self.ended.contains(&turn) {
            return None;
        }
        if matches!(v["hook_event_name"].as_str()?, "Stop" | "Interrupt") {
            let out = self.end(&turn, v["hook_event_name"] == "Interrupt");
            remember(&mut self.ended, turn);
            return Some(out);
        }
        let key = ActivityKey::new(v["tool_use_id"].as_str()?).ok()?;
        if self.finished.contains(&key) {
            return None;
        }
        let pending = self.pending.iter_mut().find(|c| c.key == key);
        if v["hook_event_name"] == "PostToolUse" {
            if let Some(call) = pending {
                if call.turn != turn {
                    return None;
                }
                call.output = Some(v["tool_response"].as_str()?.to_owned());
                call.remaining = GRACE_TICKS;
            }
            remember(&mut self.finished, key);
            return None;
        }
        if pending.is_some() || self.pending.len() >= MAX_CALLS {
            return None;
        }
        let call = Call {
            turn,
            key,
            visible: active || replaying,
            command: v["tool_input"]["command"].as_str()?.to_owned(),
            output: None,
            // A lost Stop and PostToolUse must not leave a permanent start.
            remaining: 1800,
        };
        let out = (active && !replaying).then(|| vec![call.start()]);
        self.pending.push(call);
        out
    }

    pub(super) fn file_end(&mut self, turn: ActivityKey) {
        if !self.ended.contains(&turn) {
            self.end(&turn, false);
            remember(&mut self.ended, turn);
        }
    }

    fn end(&mut self, turn: &ActivityKey, interrupt: bool) -> Vec<AgentOutput> {
        // Interrupt has no tool id. Without a rollout, only one outstanding
        // Bash call can be identified. A PostToolUse already ended its call.
        let mut out = vec![];
        let running = self
            .pending
            .iter()
            .filter(|c| c.turn == *turn && c.output.is_none())
            .count();
        self.pending.retain_mut(|call| {
            if &call.turn != turn {
                return true;
            }
            if call.visible {
                call.remaining = GRACE_TICKS;
                return true;
            }
            if interrupt && running == 1 && call.output.is_none() {
                out.push(call.start());
                out.push(AgentOutput::Activity(ActivityEvent::CommandFinished {
                    key: call.key.clone(),
                    outcome: CommandOutcome::Interrupted,
                    output: String::new(),
                    at_unix_ms: None,
                }));
            }
            false
        });
        out
    }

    pub(super) fn completed(&mut self, event: &mut ActivityEvent) {
        let ActivityEvent::CommandFinished { key, output, .. } = event else {
            return;
        };
        if let Some(index) = self.pending.iter().position(|c| c.key == *key) {
            let call = self.pending.remove(index);
            if output.is_empty()
                && let Some(text) = call.output
            {
                *output = text;
            }
        }
        remember(&mut self.finished, key.clone());
    }

    pub(super) fn tick(&mut self, replaying: bool) -> Vec<AgentOutput> {
        let mut replay = false;
        self.pending.retain_mut(|call| {
            call.remaining -= 1;
            replay |= call.remaining == 0 && call.visible;
            call.remaining > 0
        });
        if !replay || replaying {
            return vec![];
        }
        // There is no "unknown" outcome or single-entry removal. Replay the
        // watched file once and keep other live commands until their own end.
        vec![AgentOutput::ActivityReset]
    }

    // PreToolUse can race the first read of an empty or newly created rollout.
    // Once its header matches, show only calls that are still running.
    pub(super) fn activate(&mut self, out: &mut Vec<AgentOutput>) {
        for call in &mut self.pending {
            if !call.visible && call.output.is_none() {
                call.visible = true;
                out.push(call.start());
            }
        }
    }

    pub(super) fn restore(&self, out: &mut Vec<AgentOutput>) {
        out.extend(self.pending.iter().filter(|c| c.visible).map(Call::start));
    }
}

#[cfg(test)]
mod tests {
    use crate::CodexAdapter;
    use serde_json::{Value, json};
    use witty_core::messaging::AgentProcess;
    use witty_core::{
        ActivityEvent::{CommandFinished, CommandStarted},
        AgentAdapter, AgentInput, AgentMonitor,
        AgentOutput::{self, Activity},
        CommandOutcome, Detection, ForegroundProcess, MonitorContext, TerminalId,
    };

    const ID: &str = "bbbb0002-bbbb-4bbb-8bbb-000000000002";
    const OTHER: &str = "bbbb0003-bbbb-4bbb-8bbb-000000000003";
    const ROOT: &str = "/codex/sessions";
    const SAMPLE: &str = include_str!("../../tests/fixtures/parity/codex/hooks.jsonl");
    const FILE: &str = include_str!(
        "../../tests/fixtures/parity/codex/sessions/2026/12/19/rollout-2026-12-19T10-00-00-bbbb0002-bbbb-4bbb-8bbb-000000000002.jsonl"
    );

    fn path() -> String {
        format!("{ROOT}/2026/12/19/rollout-2026-12-19T10-00-00-{ID}.jsonl")
    }

    fn raw(n: usize) -> Value {
        serde_json::from_str(SAMPLE.lines().nth(n).unwrap()).unwrap()
    }

    fn input(payload: &Value) -> AgentInput {
        let adapter = CodexAdapter::new(None);
        let json = adapter
            .integration()
            .unwrap()
            .reduce_hook(payload.to_string().as_bytes())
            .unwrap();
        AgentInput::Hook {
            json,
            own_process: true,
        }
    }

    fn row(n: usize) -> AgentInput {
        AgentInput::FileAppended {
            path: path(),
            bytes: format!("{}\n", FILE.lines().nth(n).unwrap()).into_bytes(),
        }
    }

    /// A Codex CLI's monitor, in session `ID` by its hook. Without `rollouts` its home is not the one Witty reads.
    fn monitor(rollouts: bool) -> Box<dyn AgentMonitor> {
        let adapter = CodexAdapter::new(Some("/codex".into()));
        let (mut m, _) = adapter.monitor(MonitorContext {
            terminal: TerminalId::from(1),
            cwd: None,
            detection: Detection::ByHook,
            foreground: Some(ForegroundProcess {
                name: "codex".into(),
                argv: vec!["codex".into()],
                env: if rollouts {
                    vec![]
                } else {
                    vec![("CODEX_HOME".into(), "/other".into())]
                },
                ..Default::default()
            }),
        });
        let mut hook = raw(0);
        hook["transcript_path"] = json!("/codex/auth.json");
        let out = m.handle(input(&hook));
        if rollouts {
            let suffix = format!("-{ID}.jsonl");
            assert!(out.contains(&AgentOutput::FindNested {
                root: ROOT.into(),
                depth: 3,
                suffix: suffix.clone()
            }));
            assert_eq!(
                m.handle(AgentInput::FoundNested {
                    root: ROOT.into(),
                    depth: 3,
                    suffix,
                    paths: vec![path()]
                }),
                [AgentOutput::Watch { path: path() }]
            );
            m.handle(row(0));
        } else {
            assert!(out.iter().all(|o| matches!(o, AgentOutput::Session(_))));
        }
        m
    }

    #[test]
    fn reduced_tool_pair_keeps_outcome() {
        let mut post = raw(4);
        post["prompt"] = json!("never forward");
        post["tool_response"] = json!(format!(
            "Process exited with code 0\nOutput:\n{}",
            "\0".repeat(crate::HOOK_LINE_MAX)
        ));
        let input_post = input(&post);
        let AgentInput::Hook { json, .. } = &input_post else {
            unreachable!()
        };
        let v: Value = serde_json::from_slice(json).unwrap();
        assert!(v.get("prompt").is_none());
        assert!(
            v["tool_response"]
                .as_str()
                .unwrap()
                .starts_with("Process exited")
        );
        let process = AgentProcess {
            pid: u32::MAX,
            start_ticks: u64::MAX,
        };
        assert!(
            crate::hook_line(u64::MAX, &CodexAdapter::new(None).id(), Some(process), json)
                .is_some()
        );
        let mut m = monitor(true);
        assert!(
            matches!(&m.handle(input(&raw(3)))[..], [Activity(CommandStarted {command,..})] if command=="ls /witty-example-nonexistent")
        );
        assert_eq!(m.handle(input_post), [] as [AgentOutput; 0]);
        assert!(
            matches!(&m.handle(row(3))[..], [Activity(CommandStarted{..}),Activity(CommandFinished {outcome:CommandOutcome::Failed{exit:Some(2)},output,..})] if output=="Example missing\n")
        );

        let mut hooks = monitor(false);
        for i in 1..=4 {
            assert_eq!(hooks.handle(input(&raw(i))), [] as [AgentOutput; 0]);
        }
        assert_eq!(hooks.handle(input(&raw(6))), [] as [AgentOutput; 0]);
    }

    #[test]
    fn unrelated_turn_cannot_interrupt() {
        let mut m = monitor(false);
        m.handle(input(&raw(5)));
        for (field, value) in [("session_id", OTHER), ("turn_id", "other")] {
            let mut wrong = raw(6);
            wrong[field] = json!(value);
            assert_eq!(m.handle(input(&wrong)), [] as [AgentOutput; 0]);
        }
        assert!(
            matches!(&m.handle(input(&raw(6)))[..], [Activity(CommandStarted{command,..}), Activity(CommandFinished{outcome:CommandOutcome::Interrupted,..})] if command=="sleep 600")
        );
        assert_eq!(m.handle(input(&raw(6))), [] as [AgentOutput; 0]);
        assert_eq!(m.handle(input(&raw(5))), [] as [AgentOutput; 0]);
        assert_eq!(m.handle(input(&raw(6))), [] as [AgentOutput; 0]);
    }

    #[test]
    fn hook_and_rollout_show_one_command() {
        for pre_first in [true, false] {
            let mut m = monitor(true);
            // Another pre-tool handler may rewrite this before execution.
            let mut proposed = raw(1);
            proposed["tool_input"]["command"] = json!("echo proposed");
            let pre = input(&proposed);
            let mut out = vec![];
            if pre_first {
                out.extend(m.handle(pre.clone()));
                assert!(
                    matches!(&out[..],[Activity(CommandStarted{command,..})] if command=="echo proposed")
                );
            }
            out.extend(m.handle(row(2)));
            out.extend(m.handle(pre));
            out.extend(m.handle(input(&raw(2))));
            let mut log = witty_core::ActivityLog::new(witty_core::ActivityLimits::default());
            for event in out {
                let Activity(event) = event else {
                    panic!("unexpected {event:?}")
                };
                log.apply(event);
            }
            assert_eq!(log.entries().count(), 1);
            let e = log.entries().next().unwrap();
            assert_eq!(e.command, "pwd");
            assert_eq!(e.state, witty_core::EntryState::Passed);
            assert_eq!(e.duration_ms, Some(1000));
            assert_eq!(e.output, "/work/project\n");
            assert_eq!(
                m.handle(AgentInput::FileReset { path: path() }),
                [AgentOutput::ActivityReset]
            );
            m.handle(row(0));
            assert_eq!(m.handle(row(2)).len(), 2);
        }
    }

    #[test]
    fn codex_filters_child_and_review_events_and_never_falls_back_to_prompt() {
        let adapter = CodexAdapter::new(None);
        for k in [
            "agent_id",
            "agent_type",
            "parent_tool_use_id",
            "review_only",
            "tool_target_is_remote",
            "parent_thread_id",
        ] {
            let mut pre = raw(1);
            pre[k] = if matches!(k, "review_only" | "tool_target_is_remote") {
                json!(true)
            } else {
                json!("child")
            };
            assert!(
                adapter
                    .integration()
                    .unwrap()
                    .reduce_hook(pre.to_string().as_bytes())
                    .is_none(),
                "{k}"
            );
        }
        let mut pre = raw(1);
        pre["tool_input"] = json!({});
        pre["prompt"] = json!("not a command");
        assert!(
            adapter
                .integration()
                .unwrap()
                .reduce_hook(pre.to_string().as_bytes())
                .is_none()
        );
        let mut m = monitor(true);
        for n in [0, 1, 2, 6] {
            let mut foreign = raw(n);
            foreign["session_id"] = json!(OTHER);
            let mut foreign = input(&foreign);
            if let AgentInput::Hook { own_process, .. } = &mut foreign {
                *own_process = false;
            }
            assert_eq!(m.handle(foreign), [] as [AgentOutput; 0]);
        }
    }

    #[test]
    fn codex_recovers_an_orphan_once_without_another_search() {
        let mut m = monitor(true);
        m.handle(input(&raw(1)));
        m.handle(input(&raw(2)));
        let mut out = vec![];
        for _ in 0..10 {
            out.extend(m.handle(AgentInput::Tick));
        }
        assert_eq!(
            out,
            [
                AgentOutput::ActivityReset,
                AgentOutput::Watch { path: path() }
            ]
        );
        m.handle(row(0));
        assert_eq!(m.handle(row(2)).len(), 2);
    }

    #[test]
    fn codex_late_starts_cannot_revive_an_ended_call_or_turn() {
        let mut m = monitor(true);
        for i in [2, 1, 7, 3, 6, 5] {
            assert!(m.handle(input(&raw(i))).is_empty(), "{i}");
        }
        assert_eq!(m.handle(row(2)).len(), 2);
    }

    #[test]
    fn codex_session_start_and_title_share_a_single_lookup() {
        let mut m = monitor(true);
        let index = "/codex/session_index.jsonl";
        assert_eq!(
            m.handle(AgentInput::FileAppended {
                path: index.into(),
                bytes: include_bytes!("../../tests/fixtures/parity/codex/session_index.jsonl")
                    .to_vec()
            }),
            [] as [AgentOutput; 0]
        );
        assert_eq!(
            m.handle(AgentInput::TerminalTitle("parity sample | project".into())),
            [AgentOutput::Title("parity sample".into())]
        );
        assert_eq!(m.handle(input(&raw(0))), [] as [AgentOutput; 0]);
        assert_eq!(m.handle(input(&raw(1))).len(), 1);
        let reset = m.handle(AgentInput::FileReset { path: index.into() });
        assert!(reset.contains(&AgentOutput::ActivityReset));
        assert_eq!(m.handle(input(&raw(6))), [] as [AgentOutput; 0]);
    }

    #[test]
    fn rollout_end_disarms_early_and_late_hook_starts() {
        for event in ["task_complete", "turn_aborted"] {
            let AgentInput::FileAppended { path, bytes } = row(6) else {
                unreachable!()
            };
            let ended = AgentInput::FileAppended {
                path,
                bytes: String::from_utf8(bytes)
                    .unwrap()
                    .replace("turn_aborted", event)
                    .into_bytes(),
            };
            let mut m = monitor(true);
            m.handle(row(1));
            m.handle(ended.clone());
            assert_eq!(m.handle(input(&raw(1))), [] as [AgentOutput; 0]);
            let mut m = monitor(true);
            m.handle(row(1));
            assert_eq!(m.handle(input(&raw(1))).len(), 1);
            m.handle(ended);
            m.handle(AgentInput::Tick);
            assert!(
                m.handle(AgentInput::Tick)
                    .contains(&AgentOutput::ActivityReset)
            );
        }
    }

    #[test]
    fn rollout_results_win_over_turn_end_in_the_same_chunk() {
        let mut m = monitor(true);
        m.handle(input(&raw(1)));
        m.handle(input(&raw(5)));
        let out = m.handle(AgentInput::FileAppended {
            path: path(),
            bytes: FILE.as_bytes().to_vec(),
        });
        let (activity, rest) = out.split_at(6);
        assert!(activity.iter().all(|o| matches!(o, Activity(_))));
        assert_eq!(rest, [AgentOutput::Idle(false), AgentOutput::Idle(true)]);
        for _ in 0..3 {
            assert_eq!(m.handle(AgentInput::Tick), [] as [AgentOutput; 0]);
        }
    }

    #[test]
    fn codex_survivors_follow_the_whole_replayed_history() {
        for mode in ["running", "completed", "reset"] {
            let mut m = monitor(true);
            m.handle(row(2));
            for n in [1, 2] {
                let mut orphan = raw(n);
                orphan["tool_use_id"] = json!("orphan");
                m.handle(input(&orphan));
            }
            let survivor = m.handle(input(&raw(3)));
            assert_eq!(survivor.len(), 1);
            m.handle(AgentInput::Tick);
            assert_eq!(
                m.handle(AgentInput::Tick),
                [
                    AgentOutput::ActivityReset,
                    AgentOutput::Watch { path: path() }
                ]
            );
            assert_eq!(m.handle(row(0)), [] as [AgentOutput; 0]);
            assert_eq!(m.handle(AgentInput::Tick), [] as [AgentOutput; 0]);
            if mode == "reset" {
                m.handle(AgentInput::FileReset { path: path() });
                m.handle(row(0));
            }
            let mut bytes = format!("{}\n", FILE.lines().nth(2).unwrap());
            if mode == "completed" {
                bytes.push_str(FILE.lines().nth(3).unwrap());
                bytes.push('\n');
            }
            let history = m.handle(AgentInput::FileAppended {
                path: path(),
                bytes: bytes.into_bytes(),
            });
            match mode {
                "running" => assert_eq!(&history[2..], survivor),
                "completed" => assert!(matches!(
                    &history[2..],
                    [
                        Activity(CommandStarted { .. }),
                        Activity(CommandFinished { .. })
                    ]
                )),
                _ => assert_eq!(history.len(), 2),
            }
            assert_eq!(m.handle(AgentInput::Tick), [] as [AgentOutput; 0]);
        }
    }

    /// A history that is read again says nothing new of the turns.
    #[test]
    fn a_replay_tells_no_turn_again() {
        let mut m = monitor(true);
        assert_eq!(m.handle(row(1)), [AgentOutput::Idle(false)]);
        for n in [1, 2] {
            m.handle(input(&raw(n)));
        }
        m.handle(AgentInput::Tick);
        let replay = m.handle(AgentInput::Tick);
        assert!(replay.contains(&AgentOutput::Watch { path: path() }));
        assert_eq!(m.handle(row(0)), [] as [AgentOutput; 0]);
        assert_eq!(m.handle(row(1)), [] as [AgentOutput; 0]);
        assert_eq!(m.handle(row(6)), [AgentOutput::Idle(true)]);
    }
}
