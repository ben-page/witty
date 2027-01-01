//! Messages between agents in the router (ADR-0022): finds which agent calls on the control socket, answers it, asks
//! the user's permission on the connection of the agent that sends, gives the notices, and saves. The rules are the
//! [`Mailbox`](witty_core::messaging::Mailbox)'s; what is kept beside it is in [`state`].
//!
//! Nothing here waits. A reply is queued for its connection's thread, a wake for the agent host, a save for the persist
//! thread. A notice held for the user's keys is one of the loop's timers, and the end of a connection that a question
//! is open on wakes the loop.
//!
//! Only a window's keys count as the user. What a program prints, and what is asked on the control socket, never do.

mod consent;
mod feed;
mod replies;
mod socket;
mod state;
#[cfg(test)]
mod tests;
mod waiters;

use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use witty_agents::{
    AgentCmd, Caller, ConnectionId, ControlCall, ControlReply, ControlRequest, ReplySender,
};
use witty_core::messaging::{
    AgentProcess, Answer, MessageId, Pair, PartyId, Question, SavedMailbox, SendError, SendOutcome,
    Withdrawal,
};
use witty_core::{AdapterId, AgentEvent, AgentSessionId, CallerId, Status, TerminalId};
use witty_protocol::WireName;

pub(crate) use feed::MessageViews;
pub(super) use socket::ControlSocket;
pub use state::ControlEvents;
pub(super) use state::Messages;

use super::Router;
use super::takeover::server_process;
use crate::view::{ViewInputs, terminal_title};
use feed::{Hindrance, restart};
use replies::{
    Refusal, agent_row, message_row, needs_restart, question, question_after_a_loss, state_word,
};
use state::{Kind, OpenQuestion};

/// An answer this soon after its question is a program's: no person is that fast. It means that the agent could not show
/// the question.
const ANSWERED_BY_NO_ONE: Duration = Duration::from_millis(100);

/// Whether an answer says that the pair must stop.
fn is_no(action: &str) -> bool {
    matches!(action, "decline" | "cancel")
}

/// Logs what became of the last save of the messages.
pub(super) fn log_last_save(saved: Result<bool, RecvTimeoutError>) {
    match saved {
        Ok(true) => tracing::debug!("the messages between agents are saved"),
        Ok(false) | Err(RecvTimeoutError::Disconnected) => {
            tracing::warn!("the last messages between agents were not saved; some may be lost");
        }
        Err(RecvTimeoutError::Timeout) => tracing::warn!(
            "the messages between agents were not saved in time; the last may be lost"
        ),
    }
}

/// A call's reply; `None` when it stays open.
type Outcome = Result<Option<ControlReply>, Refusal>;

impl Router {
    // The agents.

    /// Applies what `ev` says of an agent's identity to the mailbox. Called for every event of the agent host, after
    /// the model has it.
    pub(super) fn message_event(&mut self, ev: AgentEvent) {
        let now = self.now.unix_ms;
        let t = match ev {
            AgentEvent::Detected {
                terminal,
                adapter,
                name,
                icon: _,
            } => {
                if !self.terminals.contains(terminal) {
                    return;
                }
                self.messages.detected(terminal, adapter, name, now);
                terminal
            }
            AgentEvent::Ended { terminal } => {
                self.messages.ended(terminal, now);
                return;
            }
            AgentEvent::Process { terminal, process } => {
                self.messages.process(terminal, process, now);
                terminal
            }
            AgentEvent::NeedsRestart { terminal, needed } => {
                self.messages.needs_restart(terminal, needed);
                return;
            }
            AgentEvent::Session { terminal, session } => {
                self.messages.session(terminal, Some(session));
                terminal
            }
            AgentEvent::SessionCleared { terminal } => {
                self.messages.session(terminal, None);
                terminal
            }
            AgentEvent::Conversation {
                terminal,
                session,
                exists,
            } => {
                self.messages.conversation(terminal, &session, exists);
                return;
            }
            AgentEvent::Idle { terminal, idle } => {
                self.messages.idle(terminal, idle);
                return;
            }
            AgentEvent::Messaging {
                adapter,
                name,
                on,
                change,
                caller,
                waits,
            } => {
                let kind = Kind {
                    on,
                    change,
                    caller,
                    waits,
                };
                let names = &mut self.messages.kind_names;
                names.insert(adapter.clone(), WireName::cut(name));
                self.messages.set_kind(adapter, kind, now);
                self.follow_agents();
                return;
            }
            AgentEvent::NoticeTaken {
                terminal,
                session,
                wake,
            } => {
                self.messages.waiters.settle(terminal, &session, wake);
                return;
            }
            AgentEvent::WakeFailed {
                terminal,
                session,
                wake,
                why,
            } => {
                let of = (&session, wake);
                self.messages.wake_failed(terminal, of, &why, now);
                return;
            }
            // A title is looked at when an agent's name is needed. An agent behind the shell keeps its process.
            AgentEvent::Title { .. }
            | AgentEvent::Background { .. }
            | AgentEvent::Activity { .. }
            | AgentEvent::ActivityReset { .. }
            | AgentEvent::ConsentNeeded { .. }
            | AgentEvent::MessagesConsentNeeded { .. }
            | AgentEvent::Notice(_) => return,
        };
        self.follow_agent(t);
    }

    /// Tells the mailbox of the agent in terminal `t` as it is now, if it follows it.
    pub(super) fn follow_agent(&mut self, t: TerminalId) {
        if !self.messages.follows(t) {
            return;
        }
        let inputs = ViewInputs {
            status: self.status.board(),
            messages: &self.messages.views,
        };
        let name = terminal_title(t, &self.model, &inputs);
        let tab_name = self
            .model
            .workspace_of(t)
            .and_then(|ws| self.model.workspace(ws))
            .and_then(|ws| ws.tabs.iter().find(|tab| tab.terminals() == [t]))
            .and_then(|tab| tab.custom_title.clone());
        self.messages.see(t, &name, tab_name, self.now.unix_ms);
    }

    /// [`follow_agent`](Self::follow_agent) for every agent: names change without an event of the agent host.
    fn follow_agents(&mut self) {
        for t in self.messages.terminals() {
            self.follow_agent(t);
        }
    }

    /// The user pressed a key in terminal `t`, or typed or pasted text there; `enter` for Enter alone. Costs one lookup
    /// in a terminal without an agent. An Enter while the agent is behind the shell is the shell's.
    pub(super) fn typed_to_agent(&mut self, t: TerminalId, enter: bool) {
        let Some(a) = self.messages.agent(t).filter(|a| !a.exited) else {
            return;
        };
        let enter = enter && a.detected && !self.agents.background(t);
        let now = self.now.unix_ms;
        if self.messages.mailbox.user_typed(t, enter, now) {
            self.messages.touch();
        }
    }

    // The calls.

    /// Handles a call on the control socket. Every one gets a reply, or its question's.
    pub(super) fn control_call(&mut self, call: ControlCall) {
        let reply = call.reply.clone();
        let outcome = if self.hands_over() {
            self.call_in_upgrade(&call)
        } else {
            self.follow_agents();
            self.answer_call(call)
        };
        let answer = match outcome {
            Ok(None) => return,
            Ok(Some(answer)) => answer,
            Err(refused) => refused.reply(),
        };
        // A peer that has left needs no answer.
        let _ = reply.send(answer);
    }

    /// Handles a call while an upgrade runs. The new server goes on with the messages as this one saves them last, and
    /// the agent asks that one again. A No counts here all the same, for the user is not to be asked twice; a Yes can be
    /// asked for again.
    fn call_in_upgrade(&mut self, call: &ControlCall) -> Outcome {
        if let ControlRequest::Answer { action } = &call.request
            && is_no(action)
        {
            return self.question_answered(call.connection, action, call.answered_after);
        }
        self.withdraw_question(call.connection);
        Err(Refusal::restarting())
    }

    fn answer_call(&mut self, call: ControlCall) -> Outcome {
        let process = call.agent_process;
        match call.request {
            ControlRequest::List { caller } => {
                let me = self.calling_party(&caller, process)?;
                Ok(Some(self.list_agents(me)))
            }
            ControlRequest::Send { caller, to, text } => {
                let me = self.calling_party(&caller, process)?;
                let to = self.messages.mailbox.resolve(me, &to)?;
                if let Some(p) = self.messages.mailbox.party(to)
                    && self.messages.kind_of(p).is_none()
                {
                    return Err(Refusal::cannot_receive(p));
                }
                let now = self.now.unix_ms;
                let sent = self.messages.mailbox.send(me, to, text, now)?;
                self.sent(sent, call.connection, call.reply, call.gone)
            }
            ControlRequest::Reply {
                caller,
                message_id,
                text,
            } => {
                let me = self.calling_party(&caller, process)?;
                let id: MessageId = message_id
                    .trim()
                    .parse()
                    .map_err(|_| SendError::UnknownMessage)?;
                let now = self.now.unix_ms;
                let sent = self.messages.mailbox.reply(me, id, text, now)?;
                self.sent(sent, call.connection, call.reply, call.gone)
            }
            ControlRequest::Read { caller } => {
                let me = self.calling_party(&caller, process)?;
                self.read_messages(me, call.connection, &call.reply, call.gone);
                Ok(None)
            }
            ControlRequest::Answer { action } => {
                self.question_answered(call.connection, &action, call.answered_after)
            }
            ControlRequest::Wait {
                caller,
                reconnecting,
            } => {
                let (t, process) = self.waiting_agent(&caller, process)?;
                let call = (call.connection, call.reply, call.gone);
                self.messages.wait(t, process, call, reconnecting);
                self.run_notices();
                Ok(None)
            }
        }
    }

    /// How agents of `caller`'s kind call, if messages are on for it.
    fn calling_kind(&self, caller: &Caller) -> Result<(AdapterId, Kind), Refusal> {
        let adapter = AdapterId::new(&caller.adapter).map_err(|_| Refusal::bad_caller())?;
        match self.messages.kinds.get(&adapter) {
            Some(kind) if kind.on => Ok((adapter, *kind)),
            _ => Err(Refusal::kind_off()),
        }
    }

    /// The agent that calls, looked up anew for each call: its id can change between two.
    fn calling_party(
        &self,
        caller: &Caller,
        process: Option<AgentProcess>,
    ) -> Result<PartyId, Refusal> {
        let (adapter, kind) = self.calling_kind(caller)?;
        let mailbox = &self.messages.mailbox;
        match kind.caller {
            CallerId::Terminal => caller
                .terminal
                .and_then(|t| mailbox.party_at(TerminalId::from(t)))
                .filter(|p| p.adapter == adapter && process.is_some() && p.process == process)
                .map(|p| p.id)
                .ok_or_else(|| self.unseen_or(caller, Refusal::not_the_agent)),
            // The terminal it names never says who it is: the process that calls can serve many.
            CallerId::Session => {
                let session = caller
                    .thread
                    .as_deref()
                    .and_then(|s| AgentSessionId::new(s).ok())
                    .ok_or_else(Refusal::unknown_session)?;
                match mailbox.party_of_session(&adapter, &session) {
                    Ok(p) => Ok(p.id),
                    Err(SendError::Ambiguous(_)) => Err(Refusal::repeated_session()),
                    Err(_) => Err(self.unseen_or(caller, Refusal::unknown_session)),
                }
            }
        }
    }

    /// Why `caller` is refused: its terminal's agent was not found yet, or else `why`.
    fn unseen_or(&self, caller: &Caller, why: impl FnOnce() -> Refusal) -> Refusal {
        let unseen = caller
            .terminal
            .map(TerminalId::from)
            .filter(|t| self.terminals.contains(*t))
            .is_some_and(|t| {
                // One known from its hook alone gets its process with the next look at the terminal, and one that has
                // exited can have a successor that is not found yet.
                let agent = self.messages.agent(t);
                agent.is_none_or(|a| a.process.is_none())
            });
        if unseen { Refusal::not_seen() } else { why() }
    }

    /// The terminal and process a waiter waits for. Its agent may not have been seen there yet, but no other may have.
    fn waiting_agent(
        &self,
        caller: &Caller,
        process: Option<AgentProcess>,
    ) -> Result<(TerminalId, AgentProcess), Refusal> {
        let (adapter, kind) = self.calling_kind(caller)?;
        if !kind.waits || kind.caller != CallerId::Terminal {
            return Err(Refusal::bad_caller());
        }
        let t = caller
            .terminal
            .map(TerminalId::from)
            .filter(|t| self.terminals.contains(*t));
        let (Some(t), Some(process)) = (t, process) else {
            return Err(Refusal::not_the_agent());
        };
        let other = self.messages.agent(t).is_some_and(|a| {
            a.process
                .is_some_and(|p| p != process || a.adapter != adapter)
        });
        if other {
            return Err(Refusal::not_the_agent());
        }
        Ok((t, process))
    }

    /// The agents `me` can see: every other one that runs now, unless its kind or its terminal is turned off. One that
    /// says it is idle is, also where its tab shows something else, or another agent would wait for it.
    fn list_agents(&self, me: PartyId) -> ControlReply {
        let agents = self
            .messages
            .mailbox
            .open_parties()
            .filter(|p| p.id != me && p.enabled)
            .filter_map(|p| {
                let t = p.terminal?;
                let workspace = self
                    .model
                    .workspace_of(t)
                    .and_then(|ws| self.model.workspace(ws))
                    .map_or_default(|ws| ws.name.clone());
                let board = self.status.board();
                let status = if board.says_idle(t) {
                    Status::Idle
                } else {
                    board.status(t)
                };
                let can_receive = self.messages.kind_of(p).is_some();
                Some(agent_row(
                    p,
                    workspace,
                    status,
                    can_receive,
                    self.why_wait(t),
                ))
            })
            .collect();
        ControlReply::Agents { agents }
    }

    /// Why a message waits for the agent in terminal `t`, in words for another agent.
    fn why_wait(&self, t: TerminalId) -> Option<String> {
        let a = self.messages.agent(t)?;
        Some(match self.messages.hindrance(t, a)? {
            Hindrance::Restart => needs_restart(&restart(&self.agents, &self.model, t, a)),
            Hindrance::Other(why) => why.to_owned(),
        })
    }

    /// Replies with the unread messages of `me`, as many as fit a reply: the rest stays unread, and the reply says so.
    /// Where the reply never reaches its peer, its messages are unread again.
    fn read_messages(
        &mut self,
        me: PartyId,
        connection: ConnectionId,
        reply: &ReplySender,
        gone: crossbeam_channel::Receiver<()>,
    ) {
        let mailbox = &self.messages.mailbox;
        let mut ids: Vec<MessageId> = mailbox.unread(me).map(|m| m.id).collect();
        let answer = ControlReply::messages(mailbox.unread(me).map(|m| message_row(m, mailbox)));
        if let ControlReply::Messages { messages, .. } = &answer {
            ids.truncate(messages.len());
        }
        self.messages.mailbox.mark_read(&ids);
        // What is left, if anything, may have waited for this.
        self.messages.stale = true;
        if reply.send(answer).is_ok() {
            self.messages.keep_reading(connection, ids, gone);
        } else {
            self.messages.reading_lost(&ids, self.now.unix_ms);
        }
    }

    /// Replies to a send the mailbox took: the message's state once its receiver was told, or the question for the user.
    fn sent(
        &mut self,
        outcome: SendOutcome,
        connection: ConnectionId,
        reply: ReplySender,
        gone: crossbeam_channel::Receiver<()>,
    ) -> Outcome {
        self.messages.touch();
        match outcome {
            SendOutcome::Sent(id) => Ok(Some(self.sent_reply(id))),
            SendOutcome::Ask(q) => {
                let ask = ControlReply::Ask {
                    question: self.question_text(&q),
                };
                let asker = self.messages.mailbox.party(q.from);
                // The mailbox takes a message only from an open agent, and those have a terminal.
                let Some((t, process)) = asker.and_then(|p| Some((p.terminal?, p.process))) else {
                    let now = self.now.unix_ms;
                    let _ = self.messages.mailbox.answer(
                        q.id,
                        Answer::Withdrawn(Withdrawal::Unanswered),
                        now,
                    );
                    return Err(Refusal::exited());
                };
                let taken = reply.send(ask).is_ok();
                let open = OpenQuestion::new(q.id, (t, process), reply, gone);
                self.messages.open_question(connection, open);
                if !taken {
                    self.withdraw_question(connection);
                }
                Ok(None)
            }
        }
    }

    fn sent_reply(&mut self, id: MessageId) -> ControlReply {
        self.run_notices();
        let state = self.messages.mailbox.message(id).map(|m| &m.state);
        ControlReply::Sent {
            id: id.to_string(),
            state: state.map_or_default(|s| state_word(s).to_owned()),
        }
    }

    fn question_text(&self, q: &Question) -> String {
        let mailbox = &self.messages.mailbox;
        let name = |p| {
            mailbox
                .party(p)
                .map_or_else(|| p.to_string(), |p| p.name.clone())
        };
        let (from, to) = (name(q.from), name(q.to));
        let pair = mailbox
            .pairs()
            .find(|p| [(p.a, p.b), (p.b, p.a)].contains(&(q.from, q.to)));
        if pair.is_some_and(Pair::answer_may_be_lost) {
            return question_after_a_loss(&from, &to);
        }
        question(&from, &to, pair.map_or(0, |p| p.count))
    }

    // The questions.

    /// The agent's user answered the question open on `connection`, or something answered for them, `after` it was asked.
    fn question_answered(
        &mut self,
        connection: ConnectionId,
        action: &str,
        after: Option<Duration>,
    ) -> Outcome {
        // One that has ended had its last reply, so this one goes nowhere.
        let Some(q) = self.messages.take_question(connection) else {
            return Err(Refusal::question_ended());
        };
        // Not this turn's time: a router that is late would take a program's answer for a person's.
        let by_no_one = after.is_none_or(|after| after <= ANSWERED_BY_NO_ONE);
        let (answer, refusal) = if by_no_one {
            (
                Answer::Withdrawn(Withdrawal::Unanswered),
                Refusal::not_shown(),
            )
        } else {
            match action {
                "accept" => (Answer::Continue, Refusal::question_ended()),
                a if is_no(a) => (Answer::Stop, Refusal::declined()),
                _ => (
                    Answer::Withdrawn(Withdrawal::Unanswered),
                    Refusal::bad_answer(),
                ),
            }
        };
        let now = self.now.unix_ms;
        let sent = self.messages.mailbox.answer(q.id, answer, now);
        self.messages.touch();
        match sent {
            Ok(Some(id)) => Ok(Some(self.sent_reply(id))),
            Ok(None) => Err(refusal),
            // Its terminal's agent was replaced since: there is no such question any more.
            Err(SendError::UnknownMessage) => Err(Refusal::question_ended()),
            Err(e) => Err(e.into()),
        }
    }

    /// Ends the question open on `connection`, if there is one, unanswered.
    fn withdraw_question(&mut self, connection: ConnectionId) {
        if let Some(q) = self.messages.take_question(connection) {
            let now = self.now.unix_ms;
            let _ =
                self.messages
                    .mailbox
                    .answer(q.id, Answer::Withdrawn(Withdrawal::Unanswered), now);
            self.messages.touch();
        }
    }

    /// The last reply on `connection` never reached its peer.
    pub(super) fn control_undelivered(&mut self, connection: ConnectionId) {
        self.withdraw_question(connection);
        self.messages.undelivered(connection, self.now.unix_ms);
    }

    // The timers.

    /// Whether an upgrade runs, or what came during one is still being caught up with.
    fn hands_over(&self) -> bool {
        self.takeover.is_active() || self.takeover.replaying()
    }

    /// Gives the notices that are due, and notes the agents that nothing can give one to. Not while an upgrade runs:
    /// the other server gives them.
    pub(super) fn run_notices(&mut self) {
        if self.hands_over() {
            return;
        }
        let agents = &self.agents;
        let now = (self.now.at, self.now.unix_ms);
        self.messages.give_notices(now, |terminal, session, wake| {
            agents.send(AgentCmd::Wake {
                terminal,
                session,
                wake,
            });
        });
        self.messages.look_for_waiters(now.0);
    }

    /// When the next notice is due, or an agent has been without a waiter for too long; `None` with neither.
    pub(super) fn messages_deadline(&self) -> Option<Instant> {
        self.messages.deadline().filter(|_| !self.hands_over())
    }

    // The saves.

    /// Saves the messages if they changed. Not while an upgrade runs: the file is the other server's then.
    pub(super) fn save_messages_if_changed(&mut self) {
        if !self.hands_over() {
            self.save_messages();
        }
    }

    /// Queues the messages to be saved, if they changed since the last time.
    pub(super) fn save_messages(&mut self) {
        if let Some(saved) = self.messages.take_unsaved() {
            self.persist.save_mailbox(saved);
        }
    }

    /// Queues the messages to be saved for the last time, changed or not. The receiver gets whether they are on disk
    /// ([`log_last_save`]); `None` if there is nothing to save.
    pub(super) fn save_messages_last(&mut self) -> Option<Receiver<bool>> {
        let saved = self.messages.take_all()?;
        Some(self.persist.save_mailbox_last(saved))
    }

    /// An upgrade's new server is ready: the open questions end here, the notices on their way are given again there,
    /// and the messages are saved for it, as [`save_messages_last`](Self::save_messages_last) does and naming this
    /// server, so that it can tell this save from an earlier one.
    pub(super) fn leave_messages(&mut self) -> Option<Receiver<bool>> {
        let now = self.now.unix_ms;
        self.messages.withdraw(
            now,
            Withdrawal::Unanswered,
            Some(&Refusal::restarting()),
            |_| true,
        );
        self.messages.wakes_lost(|_| true);
        let saved = SavedMailbox {
            handed_over_by: server_process(std::process::id()),
            ..self.messages.take_all()?
        };
        Some(self.persist.save_mailbox_last(saved))
    }

    /// The server stops to be started again, and the terminals that end now come back: saves the messages for the last
    /// time, and changes them no more. [`finish_exit`](Self::finish_exit) logs whether that worked.
    pub(super) fn save_messages_for_restart(&mut self) {
        let saved = self.save_messages_last();
        self.messages.for_restart = saved;
        self.messages.freeze();
    }

    /// The saved agents are matched with `live`, the terminals this server took over at its start, running. If the saved
    /// messages could not be read, the user is told.
    pub(super) fn keep_message_terminals(&mut self, live: &[TerminalId]) {
        self.messages.keep_terminals(live);
        if let Some(lost) = self.messages.take_lost() {
            self.connections.tell_of_agents(lost);
        }
        self.follow_agents();
    }
}
