//! What the router keeps for the agent host: the sink the host sends into,
//! the no-op service, and [`Agents`]: per-terminal activity logs, consent
//! requests (held for a window, or asked of one and not yet answered), and
//! the samples (foreground pid, status app) reported to the host on change.
//! No router access here; the glue is in the parent.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crossbeam_channel::{Receiver, Sender};
use witty_agents::{AgentCmd, AgentService};
use witty_core::messaging::AgentProcess;
use witty_core::{ActivityEntryId, ActivityLimits, ActivityLog, TerminalId, WindowId};
use witty_core::{
    ActivityEvent, AdapterId, AgentEvent, AgentSessionId, AgentSink, LaunchPlan, LaunchRequest,
};
use witty_protocol::{ActivityEntryView, ConsentView, MAX_ACTIVITY_OUTPUT, WireText};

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

/// A consent request for a terminal no window holds, kept until one does or
/// the terminal ends.
struct HeldConsent {
    terminal: TerminalId,
    adapter: AdapterId,
    view: ConsentView,
}

/// A consent request sent to a window and not yet answered: if that window
/// goes without answering, the request is held again, or dropped (and the
/// host told) if its terminal has ended.
struct AskedConsent {
    window: WindowId,
    terminal: TerminalId,
    adapter: AdapterId,
    view: ConsentView,
    /// The terminal ended: the window may still answer (the integration is
    /// global), but nothing holds the request again.
    ended: bool,
}

/// What the router keeps for the agent host and the activity feed.
pub(crate) struct Agents {
    service: Arc<dyn AgentService>,
    /// Every terminal's `WITTY_HOOK_SOCKET`; empty when there is none.
    hook_socket: String,
    /// Terminals the host was told started and not yet told ended.
    started: HashSet<TerminalId>,
    /// Each terminal's activity log, from its first activity event.
    logs: HashMap<TerminalId, ActivityLog>,
    /// Consent requests waiting for a window. With `asked`, at most one
    /// request per adapter: the latest.
    held: Vec<HeldConsent>,
    /// Consent requests sent to a window and not yet answered.
    asked: Vec<AskedConsent>,
    /// The foreground pid last reported per terminal.
    foreground: HashMap<TerminalId, (Option<u32>, bool)>,
    /// The terminals with an agent behind their shell.
    background: HashSet<TerminalId>,
    /// The status app last reported per terminal.
    apps: HashMap<TerminalId, String>,
    /// Last program title sampled for each detected agent.
    titles: HashMap<TerminalId, String>,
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
            asked: Vec::new(),
            foreground: HashMap::new(),
            background: HashSet::new(),
            apps: HashMap::new(),
            titles: HashMap::new(),
        }
    }

    /// The value of every terminal's `WITTY_HOOK_SOCKET` (empty for none).
    pub(crate) fn hook_socket(&self) -> &str {
        &self.hook_socket
    }

    /// Queues `cmd` for the host.
    pub(crate) fn send(&self, cmd: AgentCmd) {
        self.service.send(cmd);
    }

    /// Fixed words before a profile's command, if any.
    pub(crate) fn launch_prefix(
        &self,
        adapter: &AdapterId,
        argv: &[String],
    ) -> &'static [&'static str] {
        self.service.launch_prefix(adapter, argv)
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
    pub(crate) fn listen_hooks(&self, listener: witty_platform::Listener) -> bool {
        self.service.listen_hooks(listener)
    }

    /// Lets no agent's configuration be changed for an upgrade (see `AgentService::hold_setups`).
    pub(crate) fn hold_setups(&self) -> bool {
        self.service.hold_setups()
    }

    /// The upgrade did not happen (see `AgentService::go_on_with_setups`).
    pub(crate) fn go_on_with_setups(&self) {
        self.service.go_on_with_setups();
    }

    /// Saves the user's answers for the new server (see `AgentService::leave_answers`).
    pub(crate) fn leave_answers(&self, own: Option<AgentProcess>) -> Option<Receiver<bool>> {
        self.service.leave_answers(own)
    }

    /// The host itself, for the takeover thread.
    pub(crate) fn service(&self) -> Arc<dyn AgentService> {
        Arc::clone(&self.service)
    }

    /// `adapter`'s command that resumes `session`, if it has one.
    pub(crate) fn resume_command(
        &self,
        adapter: &AdapterId,
        session: &AgentSessionId,
    ) -> Option<Vec<String>> {
        self.service.resume_command(adapter, session)
    }

    /// What the user types to start an agent of `adapter` again, if its agents exchange messages.
    pub(crate) fn restart_command(
        &self,
        adapter: &AdapterId,
        session: Option<&AgentSessionId>,
    ) -> Option<Vec<String>> {
        self.service.restart_command(adapter, session)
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
    /// was told `t` started), and `t`'s activity log and samples go. A
    /// consent request held for `t` is dropped and the host told
    /// (`ConsentDropped`), so the next detection asks again; one asked of a
    /// window stays open there until that window answers or goes.
    pub(crate) fn forget(&mut self, t: TerminalId) {
        if self.started.remove(&t) {
            self.service.send(AgentCmd::TerminalEnded { terminal: t });
        }
        self.logs.remove(&t);
        self.foreground.remove(&t);
        self.background.remove(&t);
        self.apps.remove(&t);
        self.titles.remove(&t);
        let (dropped, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.held)
            .into_iter()
            .partition(|h| h.terminal == t);
        self.held = kept;
        for a in self.asked.iter_mut().filter(|a| a.terminal == t) {
            a.ended = true;
        }
        for h in dropped {
            self.dropped(h.adapter);
        }
    }

    /// One poll sample of terminal `t`'s foreground process group leader and
    /// whether that is its shell: reported to the host on the first sample
    /// and on every change. A program in front clears the agent behind the
    /// shell, as it does on the host.
    pub(crate) fn foreground(&mut self, t: TerminalId, pid: Option<u32>, shell: bool) {
        if !shell {
            self.background.remove(&t);
        }
        if self.foreground.insert(t, (pid, shell)) != Some((pid, shell)) {
            self.titles.remove(&t);
            self.service.send(AgentCmd::Foreground {
                terminal: t,
                pid,
                shell,
            });
        }
    }

    /// Whether the host was told what is in front in `t`.
    pub(crate) fn knows_foreground(&self, t: TerminalId) -> bool {
        self.foreground.contains_key(&t)
    }

    /// Whether an agent runs behind `t`'s shell (`claude &`, or stopped with Ctrl+Z), as the host last said; false
    /// from a program taking the foreground until the host, looking again at the shell's return, finds one.
    pub(crate) fn background(&self, t: TerminalId) -> bool {
        self.background.contains(&t)
    }

    /// The host says whether an agent runs behind `t`'s shell: true when that is a change.
    pub(crate) fn set_background(&mut self, t: TerminalId, running: bool) -> bool {
        if running {
            self.background.insert(t)
        } else {
            self.background.remove(&t)
        }
    }

    /// A replacement monitor needs a fresh sample even if the title stayed the same.
    pub(super) fn reset_title(&mut self, t: TerminalId) {
        self.titles.remove(&t);
    }

    /// Send changes at most once per poll, even if a program animates its title.
    pub(crate) fn sample_title(&mut self, terminal: TerminalId, title: &str) {
        if self.titles.get(&terminal).is_some_and(|old| old == title) {
            return;
        }
        self.titles.insert(terminal, title.to_owned());
        self.send(AgentCmd::TerminalTitle {
            terminal,
            title: title.to_owned(),
        });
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
    /// request held or asked for `adapter`.
    pub(crate) fn hold(&mut self, t: TerminalId, adapter: AdapterId, view: ConsentView) {
        self.drop_adapter(&adapter);
        self.held.push(HeldConsent {
            terminal: t,
            adapter,
            view,
        });
    }

    /// Notes `view`, for terminal `t`, as asked of window `w` until it is
    /// answered, replacing any request held or asked for `adapter`.
    pub(crate) fn ask(
        &mut self,
        w: WindowId,
        t: TerminalId,
        adapter: AdapterId,
        view: ConsentView,
    ) {
        self.drop_adapter(&adapter);
        self.asked.push(AskedConsent {
            window: w,
            terminal: t,
            adapter,
            view,
            ended: false,
        });
    }

    /// `adapter`'s request was answered: no copy of it is kept.
    pub(crate) fn answered(&mut self, adapter: &AdapterId) {
        self.drop_adapter(adapter);
    }

    /// Another question about `adapter` takes the place of its request: no copy of that is kept.
    /// Gives the window that shows it, if one does.
    pub(crate) fn replaced(&mut self, adapter: &AdapterId) -> Option<WindowId> {
        let asked = self.asked.iter().find(|a| a.adapter == *adapter);
        let window = asked.map(|a| a.window);
        self.drop_adapter(adapter);
        window
    }

    /// Window `w` went: the requests asked of it and not answered are held
    /// again, except those whose terminal ended, which are dropped and the
    /// host told. The terminals held for, each once.
    pub(crate) fn window_gone(&mut self, w: WindowId) -> Vec<TerminalId> {
        let mut terminals = Vec::new();
        let (gone, kept) = std::mem::take(&mut self.asked)
            .into_iter()
            .partition(|a| a.window == w);
        self.asked = kept;
        for a in gone {
            if a.ended {
                self.dropped(a.adapter);
                continue;
            }
            if !terminals.contains(&a.terminal) {
                terminals.push(a.terminal);
            }
            self.held.push(HeldConsent {
                terminal: a.terminal,
                adapter: a.adapter,
                view: a.view,
            });
        }
        terminals
    }

    /// Takes the requests held for terminal `t`, with the adapter each is for.
    pub(crate) fn take_held(&mut self, t: TerminalId) -> Vec<(AdapterId, ConsentView)> {
        let mut out = Vec::new();
        while let Some(i) = self.held.iter().position(|h| h.terminal == t) {
            let h = self.held.swap_remove(i);
            out.push((h.adapter, h.view));
        }
        out
    }

    /// `adapter`'s request was dropped unanswered with its terminal (held for
    /// it, or arriving after it ended): the host, which counts the question
    /// pending, is told, so the next detection asks again. No other request
    /// for `adapter` is open: the router keeps at most one per adapter, and the
    /// host asks once per adapter while its question is pending.
    pub(crate) fn dropped(&self, adapter: AdapterId) {
        self.service.send(AgentCmd::ConsentDropped { adapter });
    }

    /// Drops every request, held or asked, for `adapter`.
    fn drop_adapter(&mut self, adapter: &AdapterId) {
        self.held.retain(|h| h.adapter != *adapter);
        self.asked.retain(|a| a.adapter != *adapter);
    }
}

#[cfg(test)]
mod tests;
