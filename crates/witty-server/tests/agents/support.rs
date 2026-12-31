//! The fake agent host, the harness around it and the event builders the agents tests share.

use std::sync::Arc;
use std::time::Instant;

use super::common::{LIVENESS, TestClient, TestServer};
use crossbeam_channel::{Receiver, Sender, unbounded};
use witty_agents::{AgentCmd, AgentService};
use witty_core::{
    ActivityEvent, ActivityKey, AdapterId, AgentEvent, AgentSink, CommandOutcome,
    GlobalIntegration, LaunchPlan, LaunchRequest,
};
use witty_protocol::{ClientMsg, EntryStateView};
use witty_pty::testing::ScriptedSpawner;
use witty_server::AgentEvents;
use witty_term::ports::SpawnSpec;

/// An agent host that records what the router tells it and answers launch
/// plans with a fixed plan.
pub(super) struct FakeAgents {
    pub(super) cmds: Sender<AgentCmd>,
    pub(super) plans: Sender<(AdapterId, LaunchRequest)>,
    pub(super) plan: Option<LaunchPlan>,
}

impl AgentService for FakeAgents {
    fn send(&self, cmd: AgentCmd) {
        let _ = self.cmds.send(cmd);
    }

    fn launch_plan(&self, adapter: &AdapterId, req: &LaunchRequest) -> Option<LaunchPlan> {
        let _ = self.plans.send((adapter.clone(), req.clone()));
        self.plan.clone()
    }
}

/// A server wired to a [`FakeAgents`].
pub(super) struct Harness {
    pub(super) server: TestServer,
    /// The router's agent sink: events injected here reach the router as
    /// the agent host's would.
    pub(super) events: AgentEvents,
    pub(super) cmds: Receiver<AgentCmd>,
    pub(super) plans: Receiver<(AdapterId, LaunchRequest)>,
    pub(super) spawner: Arc<ScriptedSpawner>,
}

impl Harness {
    pub(super) fn start(plan: Option<LaunchPlan>, hook_socket: Option<&str>) -> Self {
        let (cmd_tx, cmds) = unbounded();
        let (plan_tx, plans) = unbounded();
        let mut events = None;
        let (server, spawner) = TestServer::scripted_with(|c| {
            c.agents = Arc::new(FakeAgents {
                cmds: cmd_tx,
                plans: plan_tx,
                plan,
            });
            events = Some(c.inbox.agent_events());
            c.hook_socket = hook_socket.map(str::to_owned);
        });
        let events = events.expect("the server's config was made");
        Self {
            server,
            events,
            cmds,
            plans,
            spawner,
        }
    }

    /// Takes every command sent to the agent host so far.
    pub(super) fn take_cmds(&self) -> Vec<AgentCmd> {
        self.cmds.try_iter().collect()
    }

    pub(super) fn inject(&self, ev: AgentEvent) {
        self.events.event(ev);
    }

    /// Waits for a command to the agent host matching `pred`; earlier ones
    /// are skipped.
    pub(super) fn wait_cmd(&self, what: &str, pred: impl Fn(&AgentCmd) -> bool) -> AgentCmd {
        let deadline = Instant::now() + LIVENESS;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.cmds.recv_timeout(left) {
                Ok(cmd) if pred(&cmd) => return cmd,
                Ok(_) => {}
                Err(_) => panic!("timed out waiting for {what}"),
            }
        }
    }
}

pub(super) fn id(t: u64) -> witty_core::TerminalId {
    witty_core::TerminalId::from(t)
}

pub(super) fn key(k: &str) -> ActivityKey {
    ActivityKey::new(k).expect("activity key")
}

pub(super) fn started(t: u64, k: &str, command: &str) -> AgentEvent {
    AgentEvent::Activity {
        terminal: id(t),
        events: vec![ActivityEvent::CommandStarted {
            key: key(k),
            command: command.into(),
            at_unix_ms: Some(1_000),
        }],
    }
}

pub(super) fn finished(t: u64, k: &str, output: &str) -> AgentEvent {
    AgentEvent::Activity {
        terminal: id(t),
        events: vec![ActivityEvent::CommandFinished {
            key: key(k),
            outcome: CommandOutcome::Passed,
            output: output.into(),
            at_unix_ms: Some(1_500),
        }],
    }
}

pub(super) fn consent_needed(t: u64, path: &str) -> AgentEvent {
    AgentEvent::ConsentNeeded {
        terminal: id(t),
        adapter: AdapterId::new("claude-code").expect("adapter id"),
        agent_name: "Claude Code".into(),
        integration: GlobalIntegration {
            path: path.into(),
            addition: "{\"hooks\":{}}".into(),
            summary: "summary".into(),
        },
        file_exists: true,
    }
}

/// The client's `Activity` messages for terminal `t` from index `from` on.
pub(super) fn activity_for(
    c: &TestClient,
    t: u64,
    from: usize,
) -> Vec<(bool, Vec<EntryStateView>)> {
    c.activity[from..]
        .iter()
        .filter(|(term, ..)| *term == t)
        .map(|(_, reset, entries)| (*reset, entries.iter().map(|e| e.state).collect()))
        .collect()
}

/// Detaches `c` and waits until the router has dropped it.
pub(super) fn detach(mut c: TestClient) {
    c.send(&ClientMsg::Detach);
    c.wait_eof();
}

/// The value of `key` a terminal started with `spec` sees: the last one set.
pub(super) fn env_value(spec: &SpawnSpec, key: &str) -> Option<String> {
    spec.env
        .iter()
        .rev()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.clone())
}

#[test]
fn the_fake_meets_the_agent_service_contract() {
    use witty_agents::conformance::{ExpectedService, agent_service_conformance, request};
    let dir = tempfile::tempdir().unwrap();
    let (cmds, recorded) = unbounded();
    let (plans, requests) = unbounded();
    let plan = Some(LaunchPlan {
        args: vec!["--settings".into(), "{}".into()],
        env: vec![("EXAMPLE".into(), "enabled".into())],
    });
    let fake = FakeAgents {
        cmds,
        plans,
        plan: plan.clone(),
    };
    let sent = agent_service_conformance(
        &fake,
        dir.path(),
        &ExpectedService {
            plan,
            ..ExpectedService::default()
        },
    );
    assert_eq!(recorded.try_iter().collect::<Vec<_>>(), sent);
    let adapter = AdapterId::new(witty_agents::CLAUDE_CODE_ID).unwrap();
    assert_eq!(
        requests.try_iter().collect::<Vec<_>>(),
        [(adapter, request())]
    );
}
