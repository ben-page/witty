//! Agents in the router: the agent host's events applied (detection, titles,
//! agent sessions, the activity feed per window, consent requests), facts
//! reported to the host, and the launch plan for a profile's agent. The
//! state the router keeps for this is in [`state`].
//!
//! A consent request goes to the window holding its terminal, or is held
//! until one does. One asked is kept until it is answered: a window that goes
//! without answering (a lost connection, a `Detach`, a close, a drop for
//! overflow) answered nothing, so the request is held again and asked of the
//! terminal's holder at once, if it has one. The host is not told: it still
//! counts the question asked. At most one request per adapter is kept, the
//! latest, and any answer for the adapter drops it. The question about messages between agents
//! is another one, which takes its place (`messages::consent`).
//!
//! A terminal that ends drops a request held for it, or one that arrives
//! after it ended, and the host is told (`AgentCmd::ConsentDropped`): it
//! counts the question not asked, so the next detection asks again. One asked of a window stays open there, since the
//! window may still answer (the integration is global, not the terminal's);
//! if that window goes without answering, the request is dropped and the host
//! told then.

#[cfg(test)]
mod background_tests;
mod state;
#[cfg(test)]
pub(super) mod tests;

use witty_agents::AgentCmd;
use witty_core::{AdapterId, AgentEvent, ConsentChoiceCore, GlobalIntegration, LaunchRequest};
use witty_core::{AgentInfo, AgentSessionId, TerminalId, WindowId};
use witty_protocol::{
    ActivityEntryView, ConsentAbout, ConsentChoice, ConsentKindView, ConsentView,
    MAX_ACTIVITY_ENTRIES, ServerMsg, WireName, WireText, WireVec, convert,
};

pub(super) use state::Agents;
pub use state::{AgentEvents, NoAgents};

use super::Router;
use super::view_pace::ViewCause;

/// `s` cut to a display name, as the wire carries it: the model keeps an agent's name and title no longer than a
/// view can show.
fn capped(s: String) -> String {
    WireName::cut(s).into_string()
}

/// Whether `ev` says who a terminal's agent is, or how agents exchange messages: what `messages` follows.
fn names_an_agent(ev: &AgentEvent) -> bool {
    match ev {
        AgentEvent::Detected { .. }
        | AgentEvent::Ended { .. }
        | AgentEvent::Process { .. }
        | AgentEvent::NeedsRestart { .. }
        | AgentEvent::Session { .. }
        | AgentEvent::SessionCleared { .. }
        | AgentEvent::Conversation { .. }
        | AgentEvent::Idle { .. }
        | AgentEvent::Messaging { .. }
        | AgentEvent::NoticeTaken { .. }
        | AgentEvent::WakeFailed { .. } => true,
        AgentEvent::Background { .. }
        | AgentEvent::Title { .. }
        | AgentEvent::Activity { .. }
        | AgentEvent::ActivityReset { .. }
        | AgentEvent::ConsentNeeded { .. }
        | AgentEvent::MessagesConsentNeeded { .. }
        | AgentEvent::Notice(_) => false,
    }
}

/// A consent request on the wire; `None` when its path or addition is over
/// the wire's caps (logged): the user is shown exactly what would be written,
/// never a cut of it. The agent's name and the summary are cut, as a title is.
fn consent_view(
    adapter: &AdapterId,
    agent_name: String,
    integration: GlobalIntegration,
    file_exists: bool,
) -> Option<ConsentView> {
    let (Ok(path), Ok(addition)) = (
        WireText::try_new(integration.path),
        WireText::try_new(integration.addition),
    ) else {
        tracing::warn!(%adapter, "consent request over the wire's caps; not asked");
        return None;
    };
    Some(ConsentView {
        adapter: WireText::cut(adapter.as_str()),
        agent_name: WireName::cut(agent_name),
        path,
        addition,
        file_exists,
        summary: WireText::cut(integration.summary),
        kind: ConsentKindView::Activity,
    })
}

impl Router {
    /// Adds the variables every terminal gets after the launch's own
    /// environment, so a profile cannot override them: `WITTY_TERMINAL_ID`
    /// and `WITTY_HOOK_SOCKET` (empty without a hook socket, so one inherited
    /// from the server's environment never leaks through).
    pub(super) fn terminal_env(&self, id: TerminalId, env: &mut Vec<(String, String)>) {
        env.push(("WITTY_TERMINAL_ID".to_owned(), id.get().to_string()));
        env.push((
            "WITTY_HOOK_SOCKET".to_owned(),
            self.agents.hook_socket().to_owned(),
        ));
    }

    /// The prefix and hook plan both see the original profile command.
    /// Apply them only to the copy sent to the login shell.
    pub(super) fn agent_launch(
        &self,
        terminal: TerminalId,
        adapter: Option<&AdapterId>,
        argv: &mut Vec<String>,
        env: &mut Vec<(String, String)>,
    ) {
        let Some(adapter) = adapter else {
            return;
        };
        let req = LaunchRequest {
            terminal,
            argv: argv.clone(),
        };
        let prefix = self.agents.launch_prefix(adapter, argv);
        if !prefix.is_empty() {
            argv.splice(..0, prefix.iter().map(|word| (*word).to_owned()));
        }
        if let Some(plan) = self.agents.launch_plan(adapter, &req) {
            argv.extend(plan.args);
            env.extend(plan.env);
        }
    }

    /// Terminal `t` started or was taken over: the host is told, with the
    /// adapter its launch named (`TerminalInfo.agent`, if any). `cwd` is the
    /// folder it was asked to start in (`None` for a default start, never the
    /// home folder it then starts in: a monitor would take that for the
    /// agent's), or the one the model has for a terminal taken over.
    pub(super) fn agent_terminal_started(&mut self, t: TerminalId, cwd: Option<String>) {
        let profile_adapter = self.model.terminal(t).and_then(|i| i.agent.clone());
        self.agents.started(t, cwd, profile_adapter);
    }

    /// Terminal `t` ended or was closed: the host is told once, its activity
    /// and samples go, and a consent request held for it is dropped (the host
    /// told).
    pub(super) fn agent_terminal_gone(&mut self, t: TerminalId) {
        self.agents.forget(t);
        self.messages.terminal_closed(t, self.now.unix_ms);
    }

    /// Reports terminal `t`'s status app to the host if it changed.
    pub(super) fn sync_status_app(&mut self, t: TerminalId) {
        let app = self.status.board().app(t);
        self.agents.status_app(t, app);
    }

    /// Applies an event from the agent host. Events for a terminal that is
    /// no longer running are dropped.
    pub(super) fn agent_event(&mut self, ev: AgentEvent) {
        // Copied, since most of it goes to the model; what is long is not about who the agent is.
        let identity = names_an_agent(&ev).then(|| ev.clone());
        if let AgentEvent::Ended { terminal } = &ev {
            // Its title goes with this event, and one that is only stopped is still known by it.
            self.follow_agent(*terminal);
        }
        let renamed = match &ev {
            AgentEvent::Title { terminal, .. } if self.messages.shows_names() => Some(*terminal),
            _ => None,
        };
        self.agent_changed(ev);
        if let Some(t) = renamed {
            self.follow_agent(t);
        }
        if let Some(ev) = identity {
            self.message_event(ev);
        }
    }

    fn agent_changed(&mut self, ev: AgentEvent) {
        match ev {
            AgentEvent::Detected {
                terminal,
                adapter,
                name,
                icon,
            } => {
                if !self.terminals.contains(terminal) {
                    return;
                }
                let info = AgentInfo {
                    adapter,
                    name: capped(name),
                    icon,
                    title: None,
                    session: None,
                };
                self.agents.reset_title(terminal);
                self.model.set_detected_agent(terminal, Some(info));
                self.status_changed(&[terminal], ViewCause::Immediate);
            }
            AgentEvent::Ended { terminal } => {
                if self.detected(terminal).is_some() {
                    self.model.set_detected_agent(terminal, None);
                    self.status_changed(&[terminal], ViewCause::Immediate);
                }
            }
            AgentEvent::Background { terminal, running } => {
                if !self.terminals.contains(terminal)
                    || !self.agents.set_background(terminal, running)
                {
                    return;
                }
                self.overview.mark_stale();
                if let Some(w) = self.connections.holder_of(terminal) {
                    self.poll_busy(w);
                }
            }
            AgentEvent::Title { terminal, title } => {
                let title = capped(title);
                if self
                    .detected(terminal)
                    .is_some_and(|a| a.title.as_deref() != Some(title.as_str()))
                {
                    self.model.set_agent_title(terminal, title);
                    self.status_changed(&[terminal], ViewCause::Immediate);
                }
            }
            AgentEvent::Session { terminal, session } => {
                self.session_changed(terminal, Some(session));
            }
            AgentEvent::SessionCleared { terminal } => self.session_changed(terminal, None),
            AgentEvent::Conversation {
                terminal,
                session,
                exists,
            } => self.conversation_changed(terminal, session, exists),
            AgentEvent::Activity { terminal, events } => {
                if !self.terminals.contains(terminal) {
                    return;
                }
                // One batch of the host's, however long a replay it holds,
                // is one message: at most the entries the log keeps.
                let entries = self.agents.apply_activity(terminal, events);
                if entries.is_empty() {
                    return;
                }
                if let Some(w) = self.connections.holder_of(terminal) {
                    for chunk in entries.chunks(MAX_ACTIVITY_ENTRIES) {
                        self.send_activity(w, terminal, false, chunk.to_vec());
                    }
                }
            }
            AgentEvent::ActivityReset { terminal } => {
                if !self.agents.reset_activity(terminal) {
                    return;
                }
                if let Some(w) = self.connections.holder_of(terminal) {
                    self.send_activity(w, terminal, true, Vec::new());
                }
            }
            AgentEvent::ConsentNeeded {
                terminal,
                adapter,
                agent_name,
                integration,
                file_exists,
            } => {
                let view = consent_view(&adapter, agent_name, integration, file_exists);
                self.consent_needed(terminal, adapter, view);
            }
            ev @ AgentEvent::MessagesConsentNeeded { .. } => self.ask_about_messages(ev),
            AgentEvent::Notice(text) => self.connections.tell_of_agents(text),
            // Only about messages (see `messages`).
            AgentEvent::Process { .. }
            | AgentEvent::Idle { .. }
            | AgentEvent::NeedsRestart { .. }
            | AgentEvent::Messaging { .. }
            | AgentEvent::NoticeTaken { .. }
            | AgentEvent::WakeFailed { .. } => {}
        }
    }

    /// The agent in terminal `t` has session `session` now, for the model.
    fn session_changed(&mut self, t: TerminalId, session: Option<AgentSessionId>) {
        if self.detected(t).is_none_or(|a| a.session == session) {
            return;
        }
        match session {
            Some(session) => self.model.set_agent_session(t, session),
            None => self.model.clear_agent_session(t),
        }
        self.status_changed(&[t], ViewCause::Immediate);
    }

    /// Whether agent session `session` in terminal `t` has a conversation. Without one the model has no session: it is
    /// the one that a closed or restored terminal resumes.
    fn conversation_changed(&mut self, t: TerminalId, session: AgentSessionId, exists: bool) {
        let now = self.detected(t).and_then(|a| a.session.as_ref());
        if exists && now.is_none() {
            self.session_changed(t, Some(session));
        } else if !exists && now == Some(&session) {
            self.session_changed(t, None);
        }
    }

    /// The agent detected in running terminal `t`, if any.
    fn detected(&self, t: TerminalId) -> Option<&AgentInfo> {
        if !self.terminals.contains(t) {
            return None;
        }
        self.model.terminal(t).and_then(|i| i.detected.as_ref())
    }

    /// Asks the window holding terminal `t` whether to add `adapter`'s
    /// global integration; with no window holding `t`, the request waits for
    /// one. Either way it replaces any earlier one for the same adapter. A
    /// request for a terminal that has ended (the host asked as it ended) is
    /// dropped, and the host told.
    fn consent_needed(&mut self, t: TerminalId, adapter: AdapterId, view: Option<ConsentView>) {
        if !self.terminals.contains(t) {
            self.agents.dropped(adapter);
            return;
        }
        let Some(view) = view else {
            return;
        };
        if let Some(w) = self.connections.holder_of(t) {
            self.ask_consent(w, t, adapter, view);
        } else {
            self.agents.hold(t, adapter, view);
        }
    }

    /// Sends window `w` the consent request `view` for terminal `t`, noted as
    /// asked of `w` until it is answered. A window the router no longer has
    /// cannot be asked: the request is held.
    fn ask_consent(&mut self, w: WindowId, t: TerminalId, adapter: AdapterId, view: ConsentView) {
        // One marked overflowed still counts: it is let go through
        // `let_go`, which holds the request again.
        if self.connections.any(w).is_none() {
            self.agents.hold(t, adapter, view);
            return;
        }
        self.agents.ask(w, t, adapter, view.clone());
        self.connections.send(w, ServerMsg::ConsentRequest(view));
    }

    /// Window `w` is gone: the consent requests it was asked and did not
    /// answer are held again, and each terminal's holder, if any, is asked
    /// at once (a tab that moved to another window while the request was
    /// open).
    pub(super) fn consent_window_gone(&mut self, w: WindowId) {
        self.messages_question_unanswered(w);
        for t in self.agents.window_gone(w) {
            let Some(holder) = self.connections.holder_of(t) else {
                continue;
            };
            for (adapter, view) in self.agents.take_held(t) {
                self.ask_consent(holder, t, adapter, view);
            }
        }
    }

    /// One `Activity` message for terminal `t` to window `w`; the caller sends
    /// at most `MAX_ACTIVITY_ENTRIES` entries in one.
    fn send_activity(
        &mut self,
        w: WindowId,
        t: TerminalId,
        reset: bool,
        entries: Vec<ActivityEntryView>,
    ) {
        self.connections.send(
            w,
            ServerMsg::Activity {
                term: t.into(),
                reset,
                entries: WireVec::cut(entries),
            },
        );
    }

    /// Terminals `ts` just entered window `w`'s workspace (attach, a new
    /// terminal, a tab moved in): `w` gets each one's whole activity log
    /// (`reset: true`, in as many messages as the wire's cap needs) and the
    /// consent requests held for it, and the host hears of them if a question
    /// about messages found no window.
    pub(super) fn terminals_entered(&mut self, w: WindowId, ts: &[TerminalId]) {
        for &t in ts {
            let entries = self.agents.snapshot(t);
            let mut chunks = entries.chunks(MAX_ACTIVITY_ENTRIES);
            let first = chunks.next().unwrap_or_default().to_vec();
            self.send_activity(w, t, true, first);
            for chunk in chunks {
                self.send_activity(w, t, false, chunk.to_vec());
            }
            for (adapter, view) in self.agents.take_held(t) {
                self.ask_consent(w, t, adapter, view);
            }
        }
        self.offer_missed_messages(ts);
    }

    /// `ClientMsg::ActivityOutput`: the kept output of `entry`, answered only
    /// for a terminal `w`'s workspace holds (empty for an entry not kept).
    pub(super) fn activity_output(&mut self, w: WindowId, t: TerminalId, entry: u64) {
        if self.owned(w, t).is_none() {
            return;
        }
        let (text, truncated) = self.agents.output(t, entry);
        self.connections.send(
            w,
            ServerMsg::ActivityOutput {
                term: t.into(),
                entry,
                text,
                truncated,
            },
        );
    }

    /// `ClientMsg::Consent` from window `w`: the answer goes to the host, and
    /// the router keeps no copy of the request for that adapter. An invalid
    /// adapter id is ignored.
    pub(super) fn consent(
        &mut self,
        w: WindowId,
        adapter: &str,
        about: ConsentAbout,
        choice: ConsentChoice,
    ) {
        let Some(adapter) = convert::adapter_id(adapter) else {
            tracing::debug!(
                window = w.get(),
                "consent for an invalid adapter id ignored"
            );
            return;
        };
        let choice = ConsentChoiceCore::from(choice);
        match about {
            ConsentAbout::Activity => {
                self.agents.answered(&adapter);
                self.agents.send(AgentCmd::Consent { adapter, choice });
            }
            ConsentAbout::Messages { question } => {
                self.messages.asked.answered(&adapter, question);
                self.agents.send(AgentCmd::MessagesConsent {
                    adapter,
                    question,
                    choice,
                });
            }
        }
    }
}
