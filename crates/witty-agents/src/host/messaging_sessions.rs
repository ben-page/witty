//! The open agents and messages between them: when to ask about messages by itself, and which agents have to start again
//! before they can use them.

use witty_core::{AdapterId, AgentEvent, AskedIn, ConsentState, ForegroundProcess, TerminalId};

use super::messaging_consent::NoQuestion;
use super::terminal::Terminal;
use super::{HostThread, Registered};
use crate::guard::guarded;
use crate::mcp_entry::is_server;

impl HostThread {
    /// The process of the agent of `id` that was opened last.
    pub(super) fn newest_process(&self, id: &AdapterId) -> Option<ForegroundProcess> {
        let of_kind = self.terminals.iter().filter_map(|(terminal, t)| {
            let (adapter, p) = t.process?;
            (self.adapters[adapter].id == *id).then_some((terminal, p))
        });
        let (_, p) = of_kind.max_by_key(|(terminal, _)| **terminal)?;
        self.sample(p.pid)
            .filter(|now| now.start_ticks == p.start_ticks)
    }

    /// Messages are on for `a`: tells the user what is left for them to do, and asks about the next kind.
    pub(super) fn finish_turning_on(&mut self, a: &Registered) {
        self.report_restarts(&a.id);
        let left = self.terminals.values().filter(|t| t.needs_restart);
        let left = left
            .filter(|t| t.process.is_some_and(|(i, _)| self.adapters[i].id == a.id))
            .count();
        let sessions = match left {
            0 => None,
            1 => Some("1 open session needs".to_owned()),
            n => Some(format!("{n} open sessions need")),
        };
        if let Some(sessions) = sessions {
            self.notice(format!(
                "Messages are on for {}. {sessions} a restart first: see the Messages page of the Overview.",
                a.name
            ));
        }
        self.offer_messages(None);
    }

    /// Asks about messages by itself, once there are two agents that could exchange them, or one of a kind that the user
    /// said yes to and has to be asked about again: about the kind of the agent in `newest` first, if that is given. Each
    /// kind is asked about once in a run, and never after a "Never".
    pub(super) fn offer_messages(&mut self, newest: Option<TerminalId>) {
        self.offer_among(newest, |_| true);
    }

    /// The server said for the first time what runs in `terminal`. An agent found there by its profile before, as right
    /// after an upgrade, waited for that.
    pub(super) fn agent_process_known(&mut self, terminal: TerminalId) {
        let agent = self
            .terminals
            .get(&terminal)
            .and_then(Terminal::local_agent);
        if let Some(adapter) = agent {
            let id = self.adapters[adapter].id.clone();
            self.finish_change_with(&id);
            self.offer_messages(Some(terminal));
        }
    }

    /// As [`offer_messages`](Self::offer_messages), but the question goes to one of the terminals `shown`: a window has
    /// them now, and there was none for an earlier question.
    pub(super) fn offer_messages_in(&mut self, shown: &[TerminalId]) {
        self.offer_among(None, |t| shown.contains(&t));
    }

    fn offer_among(&mut self, newest: Option<TerminalId>, can_ask: impl Fn(TerminalId) -> bool) {
        let messages = &self.messages;
        if !messages.answers.are_used() || messages.is_busy() || self.consent.is_asking(None) {
            return;
        }
        // One of a kind that the user refused has no part in it.
        let mut open: Vec<(TerminalId, usize)> = self
            .terminals
            .iter()
            .filter_map(|(id, t)| Some((*id, t.local_agent()?)))
            .filter(|(_, adapter)| {
                let a = &self.adapters[*adapter];
                a.messaging.is_some() && messages.state(&a.id) != Some(ConsentState::Never)
            })
            .collect();
        if open.len() < 2 {
            open.retain(|(_, i)| messages.answers.is_doubted(&self.adapters[*i].id));
        }
        // The question shows the command that is run, with the agent's own program, which is not known before.
        open.retain(|(id, _)| {
            can_ask(*id) && self.terminals.get(id).is_some_and(|t| t.foreground_told)
        });
        open.sort_unstable_by_key(|(id, _)| (Some(*id) != newest, std::cmp::Reverse(*id)));
        for (terminal, adapter) in open {
            let a = self.adapters[adapter].clone();
            if self.messages.on(&a.id) || self.messages.was_offered(&a.id) {
                continue;
            }
            match self.put_question(&a, AskedIn::Terminal(terminal)) {
                Ok(()) => {
                    self.messages.note_offer(a.id);
                    return;
                }
                Err(why) => self.tell_not_asked(&a, &why),
            }
        }
    }

    /// The user cannot be asked about `a`, `why`. Without a word they would take messages for on if they said yes once.
    fn tell_not_asked(&mut self, a: &Registered, why: &NoQuestion) {
        let answers = &mut self.messages.answers;
        if !answers.is_doubted(&a.id) || answers.of(&a.id).is_none_or(|a| a.told) {
            return;
        }
        answers.note_told(&a.id);
        self.save_later(&a.id);
        self.notice(format!(
            "Messages are off for {} until you turn them on again, and Witty cannot ask you about it: {why}",
            a.name
        ));
    }

    /// Tells the server which agents of `id` have to start again.
    pub(super) fn report_restarts(&mut self, id: &AdapterId) {
        let of_kind = |t: &Terminal| t.process.is_some_and(|(i, _)| self.adapters[i].id == *id);
        let terminals: Vec<TerminalId> = self
            .terminals
            .iter()
            .filter(|(_, t)| of_kind(t))
            .map(|(id, _)| *id)
            .collect();
        for terminal in terminals {
            self.report_restart(terminal);
        }
    }

    /// Tells the server whether `terminal`'s agent has to start again to use messages, if that changed.
    pub(super) fn report_restart(&mut self, terminal: TerminalId) {
        let Some(t) = self.terminals.get(&terminal) else {
            return;
        };
        let needed = t.process.is_some_and(|(adapter, p)| {
            self.is_too_old(&self.adapters[adapter], p.pid, p.start_ticks)
        });
        if let Some(t) = self.terminals.get_mut(&terminal)
            && t.needs_restart != needed
        {
            t.needs_restart = needed;
            self.sink
                .event(AgentEvent::NeedsRestart { terminal, needed });
        }
    }

    /// Whether the process of `a` that started at `start_ticks` began before messages were turned on, and has not what it
    /// needs: nothing gave it that since, and it has none from an earlier time that they were on.
    fn is_too_old(&self, a: &Registered, pid: u32, start_ticks: u64) -> bool {
        let answer = self.messages.answer(&a.id);
        let Some(answer) = answer.filter(|_| self.messages.on(&a.id)) else {
            return false;
        };
        let (Some(since), Some(now)) = (&answer.since, self.processes.now()) else {
            return false;
        };
        if since.boot != now.boot || start_ticks >= since.ticks {
            return false;
        }
        let reloading = self.messages.is_reloading(&a.id);
        let reached = (answer.reloaded || reloading)
            && self.sample(pid).is_some_and(|p| {
                guarded("takes reload", || {
                    Some(a.adapter.messaging()?.takes_reload(&p))
                })
                .flatten()
                    == Some(true)
            });
        !reached && !self.runs_our_server(&a.id, pid)
    }

    /// Whether Witty's MCP server for `id` runs as a child of process `pid`, which has the tools then. An agent keeps the
    /// server that it started with, also once the entry is gone from its configuration.
    fn runs_our_server(&self, id: &AdapterId, pid: u32) -> bool {
        let children = self.processes.children(pid).into_iter();
        children
            .filter_map(|c| self.processes.foreground(c))
            .any(|p| is_server(&p.argv, id.as_str()))
    }
}
