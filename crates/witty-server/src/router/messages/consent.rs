//! Asking the user whether to turn messages on for a kind of agent (ADR-0022). The agent host works out what would
//! change and keeps what an answer allows; here a window is found for the question.
//!
//! The question goes to the window where the user asked for messages, or to the one that shows the terminal. With none it
//! is not kept: the host is told that it was not asked, and later which terminals a window shows, so that it can ask
//! again (an upgrade's new server has its agents before its windows). It takes the place of the question about the
//! activity hook of the same kind, so that a window never shows two about one kind.

use witty_agents::AgentCmd;
use witty_core::{
    AdapterId, AgentEvent, AskedAgain, AskedIn, GlobalIntegration, TerminalId, WindowId,
};
use witty_protocol::{
    ConsentAbout, ConsentKindView, ConsentView, MAX_COMMAND, MAX_CONSENT_TEXT, ServerMsg, WireName,
    WireText,
};

use crate::router::Router;

/// A question that a window shows.
struct Asked {
    window: WindowId,
    adapter: AdapterId,
    question: u64,
    /// The user did not ask for it.
    by_itself: bool,
}

/// The questions that windows show, at most one for a kind.
#[derive(Default)]
pub(in crate::router) struct AskedKinds {
    shown: Vec<Asked>,
    /// The last one that Witty asked by itself found no window with its terminal, or went with its window.
    missed: bool,
}

impl AskedKinds {
    /// The user answered question `question` about `adapter`.
    pub(in crate::router) fn answered(&mut self, adapter: &AdapterId, question: u64) {
        self.shown
            .retain(|a| a.adapter != *adapter || a.question != question);
    }

    fn take(&mut self, adapter: &AdapterId) -> Option<Asked> {
        let i = self.shown.iter().position(|a| a.adapter == *adapter)?;
        Some(self.shown.swap_remove(i))
    }
}

/// Why the user is asked again about the agents called `name`, as a paragraph before the others.
fn asked_again(name: &str, why: AskedAgain) -> String {
    let off = match why {
        AskedAgain::Changed => {
            "What Witty set up no longer matches, so they are off until you answer."
        }
        AskedAgain::MaybeOff => {
            "If you turned them off since, that may not be saved, so they are off until you answer."
        }
        AskedAgain::Earlier => "They are off until you answer.",
    };
    format!("Messages were on for {name}. {off}\n")
}

/// What the user should know before they turn messages on for the agents called `name`, as paragraphs.
fn what_it_means(name: &str, pause_after: u8, settings: Option<&GlobalIntegration>) -> String {
    let messages = if pause_after == 1 {
        "message"
    } else {
        "messages"
    };
    let mut text = format!(
        "{name} can then write to your other agents and answer them, without asking you each time.\n\
         After {pause_after} {messages} between two agents without you, Witty asks you before the next one.\n\
         A message from an agent is marked as not coming from you.\n\
         You can turn this off again on the Messages page of the Overview."
    );
    if let Some(s) = settings {
        text.push('\n');
        text.push_str(&s.summary);
    }
    text
}

/// All that a yes would change, on the wire.
struct Changes {
    command: WireText<MAX_COMMAND>,
    path: WireText<MAX_CONSENT_TEXT>,
    addition: WireText<MAX_CONSENT_TEXT>,
}

/// `None` (logged) when a part is over the wire's caps: the user is shown all of it or not asked.
fn changes(command: String, settings: Option<GlobalIntegration>) -> Option<Changes> {
    let (path, addition) = settings.map_or_default(|s| (s.path, s.addition));
    let fits = || {
        Some(Changes {
            command: WireText::try_new(command).ok()?,
            path: WireText::try_new(path).ok()?,
            addition: WireText::try_new(addition).ok()?,
        })
    };
    let changes = fits();
    if changes.is_none() {
        tracing::warn!("a question about messages is over the wire's caps; not asked");
    }
    changes
}

impl Router {
    /// Asks what `ev` wants to know: whether to turn on messages for a kind of agent.
    pub(in crate::router) fn ask_about_messages(&mut self, ev: AgentEvent) {
        let AgentEvent::MessagesConsentNeeded {
            ask,
            adapter,
            agent_name,
            again,
            question,
            command,
            settings,
            file_exists,
        } = ev
        else {
            return;
        };
        self.withdraw_activity_question(&adapter);
        self.withdraw_messages_question(&adapter);
        let by_itself = matches!(ask, AskedIn::Terminal(_));
        let window = match ask {
            AskedIn::Window(w) => self.connections.any(w).map(|_| w),
            AskedIn::Terminal(t) => self
                .connections
                .holder_of(t)
                .filter(|_| self.terminals.contains(t)),
        };
        let mut summary = again.map_or_else(String::new, |why| asked_again(&agent_name, why));
        let pause_after = self.messages.pause_after;
        summary.push_str(&what_it_means(&agent_name, pause_after, settings.as_ref()));
        let view = changes(command, settings).map(|v| ConsentView {
            adapter: WireText::cut(adapter.as_str()),
            agent_name: WireName::cut(agent_name),
            summary: WireText::cut(summary),
            kind: ConsentKindView::Messages {
                question,
                command: v.command,
            },
            path: v.path,
            addition: v.addition,
            file_exists,
        });
        let fits = view.is_some();
        let (Some(window), Some(view)) = (window, view) else {
            self.agents
                .send(AgentCmd::MessagesConsentDropped { adapter, question });
            // One that is too long stays so.
            if fits && by_itself {
                self.messages.asked.missed = true;
                self.offer_missed_messages(&self.shown_terminals());
            }
            return;
        };
        self.messages.asked.missed = false;
        self.messages.asked.shown.push(Asked {
            window,
            adapter,
            question,
            by_itself,
        });
        self.connections
            .send(window, ServerMsg::ConsentRequest(view));
    }

    /// The question about `adapter`'s activity hook is void. The agent host knows.
    fn withdraw_activity_question(&mut self, adapter: &AdapterId) {
        if let Some(w) = self.agents.replaced(adapter) {
            self.tell_withdrawn(w, adapter, ConsentAbout::Activity);
        }
    }

    /// The question about messages for `adapter` is void. The agent host knows.
    pub(in crate::router) fn withdraw_messages_question(&mut self, adapter: &AdapterId) {
        if let Some(asked) = self.messages.asked.take(adapter) {
            let about = ConsentAbout::Messages {
                question: asked.question,
            };
            self.tell_withdrawn(asked.window, adapter, about);
        }
    }

    fn tell_withdrawn(&mut self, w: WindowId, adapter: &AdapterId, about: ConsentAbout) {
        let adapter = WireText::cut(adapter.as_str());
        self.connections
            .send(w, ServerMsg::ConsentWithdrawn { adapter, about });
    }

    /// The terminals in which a question would find a window.
    fn shown_terminals(&self) -> Vec<TerminalId> {
        let all = self.connections.windows().flat_map(|(_, s)| &s.terms);
        all.copied()
            .filter(|t| self.terminals.contains(*t))
            .collect()
    }

    /// Windows show the terminals `ts` now: the host can ask in one of them what no window showed.
    pub(in crate::router) fn offer_missed_messages(&self, ts: &[TerminalId]) {
        if self.messages.asked.missed && !ts.is_empty() {
            let shown = ts.to_vec();
            self.agents.send(AgentCmd::OfferMessages { shown });
        }
    }

    /// Window `w` is gone without an answer to what it was asked.
    pub(in crate::router) fn messages_question_unanswered(&mut self, w: WindowId) {
        let asked = &mut self.messages.asked;
        for a in asked.shown.extract_if(.., |a| a.window == w) {
            asked.missed |= a.by_itself;
            self.agents.send(AgentCmd::MessagesConsentDropped {
                adapter: a.adapter,
                question: a.question,
            });
        }
    }
}
