//! A lock and a root hook must agree. Neither a status title nor a child identifies a session.
use std::path::{Path, PathBuf};

use witty_core::{
    AgentInput, AgentMonitor, AgentOutput, AgentSessionId, ForegroundProcess, MonitorContext,
};

use super::{Program, hooks, locks, program};

fn conversation(process: &ForegroundProcess, dir: &Path) -> Option<AgentSessionId> {
    let mut ids = locks(process, dir);
    let id = AgentSessionId::new(ids.next()?).ok()?;
    ids.next().is_none().then_some(id)
}

#[derive(Default)]
enum Presence {
    #[default]
    Missing,
    Unique(AgentSessionId),
    Ambiguous,
}

#[derive(Default)]
pub(super) struct Monitor {
    local: bool,
    dir: Option<PathBuf>,
    process: Option<(u32, u64, String, Option<String>)>,
    presence: Presence,
    mode: Program,
    hook: Option<AgentSessionId>,
    session: Option<AgentSessionId>,
    commands: super::activity::Commands,
}

impl Monitor {
    pub(super) fn start(
        cx: MonitorContext,
        dir: Option<PathBuf>,
    ) -> (Box<dyn AgentMonitor>, Vec<AgentOutput>) {
        let mut monitor = Self {
            local: cx.detection.is_local(),
            dir,
            ..Self::default()
        };
        let first = monitor.handle(AgentInput::Foreground(cx.foreground));
        (Box::new(monitor), first)
    }

    fn follow(&mut self, next: Option<ForegroundProcess>) {
        let mode = program(next.as_ref(), self.dir.as_deref());
        let presence = match (&next, &self.dir) {
            (Some(p), Some(dir))
                if mode == Program::Interactive && locks(p, dir).next().is_some() =>
            {
                conversation(p, dir).map_or(Presence::Ambiguous, Presence::Unique)
            }
            _ => Presence::Missing,
        };
        // A startup hook can beat the first poll, while the login shell is
        // still in front. Bind that hook once, never across PID reuse or exec
        // of an already identified agent.
        let process = next.map(|p| (p.pid, p.start_ticks, p.name, p.exe));
        let reused = matches!((&self.process,&process),
            (Some((pid,start,..)),Some((new_pid,new_start,..))) if pid==new_pid && start!=new_start);
        let starting = self.mode == Program::Unknown && mode == Program::Interactive && !reused;
        if mode == Program::Excluded || (self.process != process && !starting) {
            self.hook = None;
        }
        self.mode = mode;
        self.process = process;
        // A vanished lock cannot fall back to an old SessionStart.
        if matches!(presence, Presence::Missing) && !matches!(self.presence, Presence::Missing) {
            self.hook = None;
        }
        self.presence = presence;
    }

    fn resolve(&mut self) -> Vec<AgentOutput> {
        let next = match &self.presence {
            Presence::Missing => self.hook.as_ref(),
            Presence::Unique(id) if self.hook.as_ref().is_none_or(|hook| hook == id) => Some(id),
            _ => None,
        };
        if next == self.session.as_ref() {
            return vec![];
        }
        let mut out = vec![];
        if self.session.is_some() {
            self.commands = super::activity::Commands::default();
            out.push(AgentOutput::ActivityReset);
        }
        self.session = next.cloned();
        out.push(
            self.session
                .clone()
                .map_or(AgentOutput::SessionCleared, AgentOutput::Session),
        );
        out
    }
}

impl AgentMonitor for Monitor {
    fn handle(&mut self, input: AgentInput) -> Vec<AgentOutput> {
        if !self.local {
            return vec![];
        }
        match input {
            AgentInput::Foreground(p) => self.follow(p),
            AgentInput::Hook { json, .. } if self.mode != Program::Excluded => {
                let Some(event) = hooks::parse(&json) else {
                    return vec![];
                };
                if event["conversationId"] != event["rootConversationId"] {
                    return vec![];
                }
                let Some(id) = event["conversationId"]
                    .as_str()
                    .and_then(|id| AgentSessionId::new(id).ok())
                else {
                    return vec![];
                };
                if event["hookEventName"] == "SessionStart" {
                    self.hook = Some(id);
                } else if self.session.as_ref() == Some(&id) {
                    return self.commands.handle(&event);
                } else {
                    return vec![];
                }
            }
            _ => return vec![],
        }
        self.resolve()
    }
}
