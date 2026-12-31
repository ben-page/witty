//! The consent dialog's pure parts: its copy, what each answer sends, and
//! the queue of requests that arrive while another dialog is open. It asks to
//! add an agent's activity hooks, or to turn on messages between agents.

use std::collections::VecDeque;
use std::mem::discriminant;

use witty_protocol::{
    ClientMsg, ConsentAbout, ConsentChoice, ConsentKindView, ConsentView, MAX_AGENT_ID, WireText,
};

/// The heading.
#[must_use]
pub fn heading(v: &ConsentView) -> String {
    match v.kind {
        ConsentKindView::Activity => {
            format!("Turn on instant activity updates for {}?", v.agent_name)
        }
        ConsentKindView::Messages { .. } => {
            format!("Let {} message your other agents?", v.agent_name)
        }
    }
}

/// A part of the dialog's body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    /// A paragraph.
    Text(String),
    /// Exactly what runs or is written, in its own monospace box.
    Exact(String),
}

/// The dialog's body: what a yes means, then everything that it runs or writes.
#[must_use]
pub fn body(v: &ConsentView) -> Vec<Part> {
    let text = |t: &str| Part::Text(t.to_owned());
    match &v.kind {
        ConsentKindView::Activity => vec![
            Part::Text(intro(v)),
            Part::Exact(v.addition.to_string()),
            Part::Text(outro(v)),
        ],
        ConsentKindView::Messages { command, .. } => {
            let mut parts: Vec<Part> = v.summary.lines().map(text).collect();
            parts.push(text("Witty runs this command:"));
            parts.push(Part::Exact(command.to_string()));
            parts.push(text("If Witty's own older entry is there, it is replaced."));
            if !v.addition.is_empty() {
                parts.push(Part::Text(format!("Then Witty adds this to {}:", v.path)));
                parts.push(Part::Exact(v.addition.to_string()));
                parts.push(Part::Text(outro(v)));
            }
            parts
        }
    }
}

/// The activity dialog's body above the addition: the adapter's sentence saying what is added and
/// why, then the exact path. An empty summary (the conformance suite refuses
/// one) leaves just the path sentence.
#[must_use]
fn intro(v: &ConsentView) -> String {
    let summary = v.summary.as_str().trim();
    if summary.is_empty() {
        format!("This adds the following to {}:", v.path)
    } else {
        format!("{summary} This adds the following to {}:", v.path)
    }
}

/// The text below the addition: what becomes of the file, and that the activity panel does without its hooks.
#[must_use]
fn outro(v: &ConsentView) -> String {
    let mut text = String::new();
    if v.file_exists {
        text.push_str("A backup of the current file is saved next to it. ");
    }
    text.push_str("Witty never changes this file without asking.");
    if v.kind == ConsentKindView::Activity {
        text.push_str(" The activity panel keeps working without these hooks.");
    }
    text
}

/// Where the user stands with an open consent dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsentPick {
    /// No answer yet.
    Open,
    /// Add button.
    Add,
    /// Not now button, Escape, or closing the window.
    NotNow,
    /// Never button.
    Never,
}

/// The answer from this frame's input: the button clicked, if any, or
/// Escape (Not now).
#[must_use]
pub fn pick(button: Option<ConsentPick>, escape: bool) -> ConsentPick {
    match button {
        Some(p) => p,
        None if escape => ConsentPick::NotNow,
        None => ConsentPick::Open,
    }
}

/// The message that answers the request `v`; `None` while still open.
#[must_use]
pub fn reply(v: &ConsentView, pick: ConsentPick) -> Option<ClientMsg> {
    let choice = match pick {
        ConsentPick::Open => return None,
        ConsentPick::Add => ConsentChoice::Add,
        ConsentPick::NotNow => ConsentChoice::NotNow,
        ConsentPick::Never => ConsentChoice::Never,
    };
    Some(answer(v, choice))
}

/// What closing the window with the dialog open sends: Not now.
#[must_use]
pub fn close_reply(v: &ConsentView) -> ClientMsg {
    answer(v, ConsentChoice::NotNow)
}

fn answer(v: &ConsentView, choice: ConsentChoice) -> ClientMsg {
    ClientMsg::Consent {
        adapter: v.adapter.clone(),
        about: v.about(),
        choice,
    }
}

/// Which dialog the window has open when a consent request arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenDialog<'a> {
    /// None.
    None,
    /// A consent dialog, for this request.
    Consent(&'a ConsentView),
    /// Any other dialog.
    Other,
}

/// Requests waiting for the open dialog to close: at most one per adapter and
/// kind, the latest winning, oldest first.
#[derive(Debug, Default)]
pub struct ConsentQueue {
    waiting: VecDeque<ConsentView>,
}

impl ConsentQueue {
    /// Takes a request arriving while `open` is open: the request to show
    /// now (the oldest waiting, so arrival order holds), or `None` when it
    /// waits or is dropped (its own dialog is already open).
    pub fn arrive(&mut self, open: OpenDialog<'_>, v: ConsentView) -> Option<ConsentView> {
        if let OpenDialog::Consent(o) = open
            && is_for(o, &v.adapter, v.about())
        {
            return None;
        }
        self.push(v);
        self.next(open == OpenDialog::None)
    }

    /// The request to show this frame: the oldest waiting, only when no
    /// dialog is open.
    pub fn next(&mut self, no_dialog_open: bool) -> Option<ConsentView> {
        if no_dialog_open {
            self.waiting.pop_front()
        } else {
            None
        }
    }

    /// Forgets the request `about` `adapter`, which its server took back.
    pub fn withdraw(&mut self, adapter: &WireText<MAX_AGENT_ID>, about: ConsentAbout) {
        self.waiting.retain(|w| !is_for(w, adapter, about));
    }

    /// Whether any request waits (a repaint is due once a dialog closes).
    #[must_use]
    pub fn is_waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Forgets every waiting request (a new connection's server never made them).
    pub fn clear(&mut self) {
        self.waiting.clear();
    }

    fn push(&mut self, v: ConsentView) {
        let same = |w: &&mut ConsentView| {
            w.adapter == v.adapter && discriminant(&w.kind) == discriminant(&v.kind)
        };
        match self.waiting.iter_mut().find(same) {
            Some(w) => *w = v,
            None => self.waiting.push_back(v),
        }
    }
}

/// Whether `v` is the request `about` `adapter`.
#[must_use]
pub fn is_for(v: &ConsentView, adapter: &WireText<MAX_AGENT_ID>, about: ConsentAbout) -> bool {
    v.adapter == *adapter && v.about() == about
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The heading and the whole body as plain text.
    fn dialog_text(v: &ConsentView) -> (String, String) {
        let parts = body(v).into_iter().map(|p| match p {
            Part::Text(t) | Part::Exact(t) => t,
        });
        (heading(v), parts.collect::<Vec<_>>().join("\n\n"))
    }

    /// A request about messages, as `question`.
    fn messages(adapter: &str, question: u64) -> ConsentView {
        let mut v = view(adapter, "{\"hooks\": {}}");
        v.summary = WireText::cut("It can write.\nYou are asked after 6 messages.");
        v.kind = ConsentKindView::Messages {
            question,
            command: WireText::cut("claude mcp add witty"),
        };
        v
    }

    fn view(adapter: &str, addition: &str) -> ConsentView {
        let mut v = ConsentView::default();
        v.adapter = witty_protocol::WireText::cut(adapter);
        v.agent_name = witty_protocol::WireName::cut("Claude Code");
        v.path = witty_protocol::WireText::cut("/home/u/.claude/settings.json");
        v.addition = witty_protocol::WireText::cut(addition);
        v.file_exists = true;
        v.summary = witty_protocol::WireText::cut(
            "Witty can add hooks to your Claude Code settings so the activity panel updates as \
             soon as a command starts or ends.",
        );
        v
    }

    #[test]
    fn the_intro_is_the_adapters_sentence() {
        let mut v = view("other", "x");
        v.agent_name = witty_protocol::WireName::cut("Other Agent");
        v.summary = witty_protocol::WireText::cut("Witty can add a plugin entry to your config.");
        assert_eq!(
            intro(&v),
            "Witty can add a plugin entry to your config. This adds the following to \
             /home/u/.claude/settings.json:"
        );
    }

    #[test]
    fn an_empty_summary_leaves_the_intro_naming_only_the_path() {
        let mut v = view("other", "x");
        v.summary = witty_protocol::WireText::default();
        assert_eq!(
            intro(&v),
            "This adds the following to /home/u/.claude/settings.json:"
        );
    }

    #[test]
    fn a_summary_over_its_cap_arrives_cut_and_the_intro_shows_the_cut() {
        let long = "word ".repeat(witty_protocol::MAX_CONSENT_SUMMARY);
        let cut = witty_protocol::WireText::<{ witty_protocol::MAX_CONSENT_SUMMARY }>::cut(&long);
        assert!(cut.as_str().len() <= witty_protocol::MAX_CONSENT_SUMMARY);
        let mut v = view("other", "x");
        v.summary = cut.clone();
        assert!(intro(&v).starts_with(cut.as_str()));
    }

    #[test]
    fn dialog_text_names_path_and_shows_exact_addition() {
        let add = "{\n  \"hooks\": {\"Stop\": []}\n}";
        let (h, b) = dialog_text(&view("claude-code", add));
        assert_eq!(h, "Turn on instant activity updates for Claude Code?");
        assert_eq!(
            b,
            format!(
                "Witty can add hooks to your Claude Code settings so the activity panel updates \
                 as soon as a command starts or ends. This adds the following to \
                 /home/u/.claude/settings.json:\n\n{add}\n\nA backup of the current file is \
                 saved next to it. Witty never changes this file without asking. The activity \
                 panel keeps working without these hooks."
            )
        );
    }

    /// There is nothing to keep a copy of.
    #[test]
    fn without_a_file_no_backup_is_promised() {
        for mut v in [view("claude-code", "{}"), messages("claude-code", 1)] {
            v.file_exists = false;
            let (_, b) = dialog_text(&v);
            assert!(!b.contains("backup"), "{b}");
            assert!(
                b.contains("Witty never changes this file without asking."),
                "{b}"
            );
        }
    }

    #[test]
    fn escape_means_not_now() {
        let p = pick(None, true);
        assert_eq!(p, ConsentPick::NotNow);
        assert_eq!(
            reply(&view("claude-code", "x"), p),
            Some(ClientMsg::Consent {
                adapter: witty_protocol::WireText::cut("claude-code"),
                about: ConsentAbout::Activity,
                choice: ConsentChoice::NotNow
            })
        );
        assert_eq!(
            close_reply(&view("claude-code", "x")),
            reply(&view("claude-code", "x"), p).unwrap()
        );
        assert_eq!(reply(&view("a", "x"), pick(None, false)), None);
    }

    #[test]
    fn buttons_map_to_their_choice() {
        let c = |p| match reply(&view("a", "x"), p) {
            Some(ClientMsg::Consent { choice, .. }) => choice,
            _ => panic!("no consent"),
        };
        assert_eq!(c(pick(Some(ConsentPick::Add), false)), ConsentChoice::Add);
        assert_eq!(
            c(pick(Some(ConsentPick::NotNow), false)),
            ConsentChoice::NotNow
        );
        assert_eq!(
            c(pick(Some(ConsentPick::Never), false)),
            ConsentChoice::Never
        );
    }

    use OpenDialog::{Consent, None as NoDialog, Other};

    #[test]
    fn arrival_shows_now_only_when_no_dialog_is_open() {
        let mut q = ConsentQueue::default();
        assert_eq!(q.arrive(NoDialog, view("a", "1")).unwrap().addition, "1");
        assert!(!q.is_waiting());
        assert!(q.arrive(Other, view("a", "2")).is_none());
        assert!(q.is_waiting());
    }

    #[test]
    fn arrival_for_the_open_adapter_is_dropped_others_queue() {
        let mut q = ConsentQueue::default();
        assert!(q.arrive(Consent(&view("a", "0")), view("a", "1")).is_none());
        assert!(!q.is_waiting());
        assert!(q.arrive(Consent(&view("a", "0")), view("b", "2")).is_none());
        assert!(q.is_waiting());
    }

    #[test]
    fn next_waits_for_the_open_dialog_and_keeps_arrival_order() {
        let mut q = ConsentQueue::default();
        q.arrive(Other, view("a", "1"));
        q.arrive(Other, view("b", "2"));
        q.arrive(Other, view("a", "3"));
        // A re-run dialog or palette closing later leaves them waiting.
        assert!(q.next(false).is_none() && q.is_waiting());
        assert_eq!(q.next(true).unwrap().addition, "3");
        // A request arriving with no dialog open shows the oldest waiting.
        assert_eq!(q.arrive(NoDialog, view("c", "4")).unwrap().adapter, "b");
        assert_eq!(q.next(true).unwrap().adapter, "c");
        assert!(q.next(true).is_none());
    }

    /// The answer names the question it was shown for.
    #[test]
    fn an_answer_about_messages_names_its_question() {
        let sent = reply(&messages("a", 7), ConsentPick::Add);
        let adapter = WireText::cut("a");
        let about = ConsentAbout::Messages { question: 7 };
        let choice = ConsentChoice::Add;
        assert_eq!(
            sent,
            Some(ClientMsg::Consent {
                adapter,
                about,
                choice
            })
        );
    }

    #[test]
    fn the_messages_dialog_shows_all_that_runs_and_is_written() {
        let (h, b) = dialog_text(&messages("claude-code", 1));
        assert_eq!(h, "Let Claude Code message your other agents?");
        assert_eq!(
            b,
            "It can write.\n\nYou are asked after 6 messages.\n\nWitty runs this command:\n\n\
             claude mcp add witty\n\nIf Witty's own older entry is there, it is replaced.\n\nThen Witty adds this to /home/u/.claude/settings.json:\n\n\
             {\"hooks\": {}}\n\nA backup of the current file is saved next to it. Witty never \
             changes this file without asking."
        );
        // An agent whose settings do not change.
        let mut v = messages("codex", 1);
        v.addition = WireText::default();
        v.path = WireText::default();
        let parts = body(&v);
        assert_eq!(
            parts[parts.len() - 2..],
            [
                Part::Exact("claude mcp add witty".into()),
                Part::Text("If Witty's own older entry is there, it is replaced.".into())
            ]
        );
    }

    #[test]
    fn a_waiting_request_is_kept_by_what_it_is_about() {
        let mut q = ConsentQueue::default();
        q.arrive(Other, view("a", "1"));
        q.arrive(Other, messages("a", 1));
        q.arrive(Other, messages("a", 2));
        q.arrive(Consent(&messages("b", 1)), messages("b", 2));
        let about = |v: Option<ConsentView>| v.map(|v| (v.adapter.to_string(), v.about()));
        let question = |question| ConsentAbout::Messages { question };
        // Taken back too late: it is another question now.
        q.withdraw(&WireText::cut("a"), question(1));
        q.withdraw(&WireText::cut("a"), ConsentAbout::Activity);
        assert_eq!(about(q.next(true)), Some(("a".into(), question(2))));
        assert_eq!(about(q.next(true)), Some(("b".into(), question(2))));
        assert_eq!(q.next(true), None);
    }

    #[test]
    fn clear_forgets_requests_from_the_old_connection() {
        let mut q = ConsentQueue::default();
        q.arrive(Other, view("a", "1"));
        q.clear();
        assert!(q.next(true).is_none());
    }
}
