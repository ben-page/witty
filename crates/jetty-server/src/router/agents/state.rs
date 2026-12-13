//! What the router keeps for the agent host: the sink the host sends into,
//! the no-op service, and [`Agents`]: per-terminal activity logs, held
//! consent requests, and the samples (foreground pid, status app) reported
//! to the host on change. No router access here; the glue is in the parent.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crossbeam_channel::Sender;
use jetty_agents::{AgentCmd, AgentService};
use jetty_core::{ActivityEntryId, ActivityLimits, ActivityLog, TerminalId};
use jetty_core::{
    ActivityEvent, AdapterId, AgentEvent, AgentSessionId, AgentSink, LaunchPlan, LaunchRequest,
};
use jetty_protocol::{ActivityEntryView, ConsentView, MAX_ACTIVITY_OUTPUT, WireText};

use crate::router::RouterMsg;

/// The agent host's [`AgentSink`] into the server: a sender into the
/// router's inbox, from [`RouterInbox::agent_events`](crate::RouterInbox::agent_events).
/// Sending never blocks (the inbox is unbounded). Events sent before the
/// server starts wait in the inbox; events after it has stopped are dropped.
#[derive(Clone)]
pub struct AgentEvents(Sender<RouterMsg>);

impl AgentEvents {
    /// A sink sending into the inbox `tx` belongs to.
    pub(crate) fn new(tx: Sender<RouterMsg>) -> Self {
        Self(tx)
    }
}

impl AgentSink for AgentEvents {
    fn event(&self, ev: AgentEvent) {
        let _ = self.0.send(RouterMsg::Agent(ev));
    }
}

/// An [`AgentService`] that does nothing: no agent features (the agent host
/// could not start, or a test does not need it).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoAgents;

impl AgentService for NoAgents {
    fn send(&self, _cmd: AgentCmd) {}

    fn launch_plan(&self, _adapter: &AdapterId, _req: &LaunchRequest) -> Option<LaunchPlan> {
        None
    }
}

/// A consent request for a terminal no window holds, kept until one does.
struct HeldConsent {
    terminal: TerminalId,
    adapter: AdapterId,
    view: ConsentView,
}

/// What the router keeps for the agent host and the activity feed.
pub(crate) struct Agents {
    service: Arc<dyn AgentService>,
    /// Every terminal's `JETTY_HOOK_SOCKET`; empty when there is none.
    hook_socket: String,
    /// Terminals the host was told started and not yet told ended.
    started: HashSet<TerminalId>,
    /// Each terminal's activity log, from its first activity event.
    logs: HashMap<TerminalId, ActivityLog>,
    /// Consent requests waiting for a window, at most one per adapter.
    held: Vec<HeldConsent>,
    /// The foreground pid last reported per terminal.
    foreground: HashMap<TerminalId, (Option<u32>, bool)>,
    /// The status app last reported per terminal.
    apps: HashMap<TerminalId, String>,
}

impl Agents {
    /// The router's agent state, talking to `service`.
    pub(crate) fn new(service: Arc<dyn AgentService>, hook_socket: Option<String>) -> Self {
        Self {
            service,
            hook_socket: hook_socket.unwrap_or_default(),
            started: HashSet::new(),
            logs: HashMap::new(),
            held: Vec::new(),
            foreground: HashMap::new(),
            apps: HashMap::new(),
        }
    }

    /// The value of every terminal's `JETTY_HOOK_SOCKET` (empty for none).
    pub(crate) fn hook_socket(&self) -> &str {
        &self.hook_socket
    }

    /// Queues `cmd` for the host.
    pub(crate) fn send(&self, cmd: AgentCmd) {
        self.service.send(cmd);
    }

    /// `adapter`'s launch plan for `req`, if it has one.
    pub(crate) fn launch_plan(
        &self,
        adapter: &AdapterId,
        req: &LaunchRequest,
    ) -> Option<LaunchPlan> {
        self.service.launch_plan(adapter, req)
    }

    /// A copy of the hook socket's listening descriptor, for an upgrade (see `AgentService::copy_hook_listener`).
    pub(crate) fn copy_hook_listener(&self) -> Option<std::os::fd::OwnedFd> {
        self.service.copy_hook_listener()
    }

    /// Stops taking hook connections, the socket file kept (see `AgentService::release_hooks`).
    pub(crate) fn release_hooks(&self) -> Option<std::os::fd::OwnedFd> {
        self.service.release_hooks()
    }

    /// Takes hook connections on `listener` from now on (see `AgentService::listen_hooks`).
    pub(crate) fn listen_hooks(&self, listener: jetty_platform::Listener) -> bool {
        self.service.listen_hooks(listener)
    }

    /// `adapter`'s command that resumes `session`, if it has one.
    pub(crate) fn resume_command(
        &self,
        adapter: &AdapterId,
        session: &AgentSessionId,
    ) -> Option<Vec<String>> {
        self.service.resume_command(adapter, session)
    }

    /// Terminal `t` started: the host is told.
    pub(crate) fn started(
        &mut self,
        t: TerminalId,
        cwd: Option<String>,
        profile_adapter: Option<AdapterId>,
    ) {
        self.started.insert(t);
        self.service.send(AgentCmd::TerminalStarted {
            terminal: t,
            cwd,
            profile_adapter,
        });
    }

    /// Terminal `t` ended or was closed: the host is told once (only if it
    /// was told `t` started), and `t`'s activity log, held consent and
    /// samples go.
    pub(crate) fn forget(&mut self, t: TerminalId) {
        if self.started.remove(&t) {
            self.service.send(AgentCmd::TerminalEnded { terminal: t });
        }
        self.logs.remove(&t);
        self.foreground.remove(&t);
        self.apps.remove(&t);
        self.held.retain(|h| h.terminal != t);
    }

    /// One poll sample of terminal `t`'s foreground process group leader and
    /// whether that is its shell: reported to the host on the first sample
    /// and on every change.
    pub(crate) fn foreground(&mut self, t: TerminalId, pid: Option<u32>, shell: bool) {
        if self.foreground.insert(t, (pid, shell)) != Some((pid, shell)) {
            self.service.send(AgentCmd::Foreground {
                terminal: t,
                pid,
                shell,
            });
        }
    }

    /// Terminal `t`'s status app (`StatusEngine::app`) now: reported when one
    /// first appears or changes, and as empty when it goes.
    pub(crate) fn status_app(&mut self, t: TerminalId, app: Option<&str>) {
        let app = match (self.apps.get(&t), app) {
            (Some(old), Some(new)) if old == new => return,
            (None, None) => return,
            (_, Some(new)) => {
                self.apps.insert(t, new.to_owned());
                new.to_owned()
            }
            (Some(_), None) => {
                self.apps.remove(&t);
                String::new()
            }
        };
        self.service.send(AgentCmd::StatusApp { terminal: t, app });
    }

    /// Applies `events` to `t`'s activity log (started on first use), in
    /// order; the entries they changed, each once, in the order first
    /// changed, as they stand after the last event. Entries the log dropped
    /// meanwhile are left out, so the result never holds more than the log
    /// keeps.
    pub(crate) fn apply_activity(
        &mut self,
        t: TerminalId,
        events: Vec<ActivityEvent>,
    ) -> Vec<ActivityEntryView> {
        let log = self
            .logs
            .entry(t)
            .or_insert_with(|| ActivityLog::new(ActivityLimits::default()));
        let mut changed: Vec<ActivityEntryId> = Vec::new();
        let mut seen: HashSet<ActivityEntryId> = HashSet::new();
        for ev in events {
            if let Some(id) = log.apply(ev)
                && seen.insert(id)
            {
                changed.push(id);
            }
        }
        changed
            .into_iter()
            .filter_map(|id| log.get(id))
            .map(ActivityEntryView::from)
            .collect()
    }

    /// Empties `t`'s activity log; false when it has none (nothing was ever
    /// sent for it).
    pub(crate) fn reset_activity(&mut self, t: TerminalId) -> bool {
        self.logs.get_mut(&t).map(ActivityLog::reset).is_some()
    }

    /// Every entry of `t`'s activity log, oldest first.
    pub(crate) fn snapshot(&self, t: TerminalId) -> Vec<ActivityEntryView> {
        self.logs
            .get(&t)
            .map_or_default(|log| log.entries().map(ActivityEntryView::from).collect())
    }

    /// The kept output of `t`'s `entry` as `(text, truncated)`, cut to the
    /// wire's cap; empty for an entry not kept.
    pub(crate) fn output(
        &self,
        t: TerminalId,
        entry: u64,
    ) -> (WireText<MAX_ACTIVITY_OUTPUT>, bool) {
        let (text, truncated) = self
            .logs
            .get(&t)
            .and_then(|log| log.get(ActivityEntryId::from(entry)))
            .map_or_default(|e| (e.output.as_str(), e.output_truncated));
        let cut = text.len() > MAX_ACTIVITY_OUTPUT;
        (WireText::cut(text), truncated || cut)
    }

    /// Keeps `view` for terminal `t` until a window holds it, replacing any
    /// request already held for `adapter`.
    pub(crate) fn hold(&mut self, t: TerminalId, adapter: AdapterId, view: ConsentView) {
        self.held.retain(|h| h.adapter != adapter);
        self.held.push(HeldConsent {
            terminal: t,
            adapter,
            view,
        });
    }

    /// Takes the requests held for terminal `t`.
    pub(crate) fn take_held(&mut self, t: TerminalId) -> Vec<ConsentView> {
        let mut out = Vec::new();
        while let Some(i) = self.held.iter().position(|h| h.terminal == t) {
            out.push(self.held.swap_remove(i).view);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jetty_core::ActivityKey;
    use parking_lot::Mutex;

    /// Records the commands sent to the host.
    #[derive(Default)]
    struct Recorder(Mutex<Vec<AgentCmd>>);

    impl AgentService for Recorder {
        fn send(&self, cmd: AgentCmd) {
            self.0.lock().push(cmd);
        }

        fn launch_plan(&self, _: &AdapterId, _: &LaunchRequest) -> Option<LaunchPlan> {
            None
        }
    }

    impl Recorder {
        fn take(&self) -> Vec<AgentCmd> {
            std::mem::take(&mut *self.0.lock())
        }
    }

    #[test]
    fn forget_ends_once_and_purges_the_terminal() {
        let host = Arc::new(Recorder::default());
        let mut a = Agents::new(Arc::clone(&host) as Arc<dyn AgentService>, None);
        let (t, other) = (TerminalId::from(1), TerminalId::from(2));
        a.started(t, None, None);
        let ev = ActivityEvent::CommandStarted {
            key: ActivityKey::new("k").expect("key"),
            command: "make".into(),
            at_unix_ms: None,
        };
        assert_eq!(a.apply_activity(t, vec![ev]).len(), 1);
        a.hold(
            t,
            AdapterId::new("claude-code").expect("adapter id"),
            ConsentView::default(),
        );
        a.hold(other, AdapterId::generic(), ConsentView::default());
        a.foreground(t, Some(7), false);
        a.status_app(t, Some("demo"));
        assert_eq!(host.take().len(), 3, "started, foreground, app");

        a.forget(t);
        a.forget(t);
        assert_eq!(host.take(), [AgentCmd::TerminalEnded { terminal: t }]);
        assert_eq!(a.snapshot(t), [], "its activity log is gone");
        assert!(!a.reset_activity(t));
        assert_eq!(a.take_held(t), [], "its held consent is gone");
        assert_eq!(a.take_held(other).len(), 1, "another terminal's stays");
        // The samples went too: the same values count as new again.
        a.foreground(t, Some(7), false);
        a.status_app(t, Some("demo"));
        assert_eq!(host.take().len(), 2);
        // Never started: never told it ended.
        a.forget(other);
        assert_eq!(host.take(), []);
    }

    /// #386: an event the agent host sends once its sink exists, before the
    /// router's first turn, waits in the inbox and the router handles it.
    /// The harness handles the attach before it drains the inbox, so the
    /// notice's broadcast has a window to show it; in production a notice
    /// queued before any window attaches reaches no window. What this proves
    /// is the delivery to the router, not the notice's audience.
    #[test]
    fn an_event_sent_before_the_routers_first_turn_is_delivered() {
        use jetty_protocol::{AttachTo, ServerMsg};

        use crate::ServerConfig;
        use crate::router::test_support::RouterHarness;

        let cfg = ServerConfig::for_tests();
        cfg.inbox
            .agent_events()
            .event(AgentEvent::Notice("early".to_owned()));
        let mut h = RouterHarness::new(cfg);
        h.attach(1, AttachTo::Default);
        let sent = h.sent(1);
        assert!(
            sent.contains(&ServerMsg::notice("early")),
            "the early notice reached the window: {sent:?}"
        );
    }
}
