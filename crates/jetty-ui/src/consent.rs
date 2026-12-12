//! The consent dialog's pure parts: its copy, what each answer sends, and
//! the queue of requests that arrive while another dialog is open.

use std::collections::VecDeque;

use jetty_protocol::{ClientMsg, ConsentChoice, ConsentView, MAX_AGENT_ID, WireText};

/// The dialog's heading and its whole body as plain text: the introduction
/// naming the path, then the exact addition, then the closing notes. (The
/// window draws the addition in its own monospace box between the parts
/// [`intro`] and [`outro`].)
#[cfg(test)]
#[must_use]
pub fn dialog_text(v: &ConsentView) -> (String, String) {
    (
        heading(v),
        format!("{}\n\n{}\n\n{}", intro(v), v.addition, outro()),
    )
}

/// The heading.
#[must_use]
pub fn heading(v: &ConsentView) -> String {
    format!("Turn on instant activity updates for {}?", v.agent_name)
}

/// The body above the addition: the adapter's sentence saying what is added and
/// why, then the exact path. An empty summary (the conformance suite refuses
/// one) leaves just the path sentence.
#[must_use]
pub fn intro(v: &ConsentView) -> String {
    let summary = v.summary.as_str().trim();
    if summary.is_empty() {
        format!("This adds the following to {}:", v.path)
    } else {
        format!("{summary} This adds the following to {}:", v.path)
    }
}

/// The body below the addition.
#[must_use]
pub fn outro() -> &'static str {
    "A backup of the current file is saved next to it. Jetty never changes this file without \
     asking. The activity panel keeps working without these hooks."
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

/// The message that answers `adapter`'s request; `None` while still open.
#[must_use]
pub fn reply(adapter: &WireText<MAX_AGENT_ID>, pick: ConsentPick) -> Option<ClientMsg> {
    let choice = match pick {
        ConsentPick::Open => return None,
        ConsentPick::Add => ConsentChoice::Add,
        ConsentPick::NotNow => ConsentChoice::NotNow,
        ConsentPick::Never => ConsentChoice::Never,
    };
    Some(ClientMsg::Consent {
        adapter: adapter.clone(),
        choice,
    })
}

/// What closing the window with the dialog open sends: Not now.
#[must_use]
pub fn close_reply(adapter: &WireText<MAX_AGENT_ID>) -> ClientMsg {
    ClientMsg::Consent {
        adapter: adapter.clone(),
        choice: ConsentChoice::NotNow,
    }
}

/// Which dialog the window has open when a consent request arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenDialog<'a> {
    /// None.
    None,
    /// A consent dialog, for this adapter.
    Consent(&'a str),
    /// Any other dialog.
    Other,
}

/// Requests waiting for the open dialog to close: at most one per adapter,
/// the latest winning, oldest adapter first.
#[derive(Debug, Default)]
pub struct ConsentQueue {
    waiting: VecDeque<ConsentView>,
}

impl ConsentQueue {
    /// Takes a request arriving while `open` is open: the request to show
    /// now (the oldest waiting, so arrival order holds), or `None` when it
    /// waits or is dropped (the adapter's own dialog is already open).
    pub fn arrive(&mut self, open: OpenDialog<'_>, v: ConsentView) -> Option<ConsentView> {
        if open == OpenDialog::Consent(v.adapter.as_str()) {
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
        match self.waiting.iter_mut().find(|w| w.adapter == v.adapter) {
            Some(w) => *w = v,
            None => self.waiting.push_back(v),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An adapter id as the consent request carried it.
    fn id(s: &str) -> WireText<MAX_AGENT_ID> {
        WireText::try_new(s).expect("within the cap")
    }

    fn view(adapter: &str, addition: &str) -> ConsentView {
        let mut v = ConsentView::default();
        v.adapter = jetty_protocol::WireText::cut(adapter);
        v.agent_name = jetty_protocol::WireName::cut("Claude Code");
        v.path = jetty_protocol::WireText::cut("/home/u/.claude/settings.json");
        v.addition = jetty_protocol::WireText::cut(addition);
        v.summary = jetty_protocol::WireText::cut(
            "Jetty can add hooks to your Claude Code settings so the activity panel updates as \
             soon as a command starts or ends.",
        );
        v
    }

    #[test]
    fn the_intro_is_the_adapters_sentence() {
        let mut v = view("other", "x");
        v.agent_name = jetty_protocol::WireName::cut("Other Agent");
        v.summary = jetty_protocol::WireText::cut("Jetty can add a plugin entry to your config.");
        assert_eq!(
            intro(&v),
            "Jetty can add a plugin entry to your config. This adds the following to \
             /home/u/.claude/settings.json:"
        );
    }

    #[test]
    fn an_empty_summary_leaves_the_intro_naming_only_the_path() {
        let mut v = view("other", "x");
        v.summary = jetty_protocol::WireText::default();
        assert_eq!(
            intro(&v),
            "This adds the following to /home/u/.claude/settings.json:"
        );
    }

    #[test]
    fn a_summary_over_its_cap_arrives_cut_and_the_intro_shows_the_cut() {
        let long = "word ".repeat(jetty_protocol::MAX_CONSENT_SUMMARY);
        let cut = jetty_protocol::WireText::<{ jetty_protocol::MAX_CONSENT_SUMMARY }>::cut(&long);
        assert!(cut.as_str().len() <= jetty_protocol::MAX_CONSENT_SUMMARY);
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
                "Jetty can add hooks to your Claude Code settings so the activity panel updates \
                 as soon as a command starts or ends. This adds the following to \
                 /home/u/.claude/settings.json:\n\n{add}\n\nA backup of the current file is \
                 saved next to it. Jetty never changes this file without asking. The activity \
                 panel keeps working without these hooks."
            )
        );
    }

    #[test]
    fn escape_means_not_now() {
        let p = pick(None, true);
        assert_eq!(p, ConsentPick::NotNow);
        assert_eq!(
            reply(&id("claude-code"), p),
            Some(ClientMsg::Consent {
                adapter: jetty_protocol::WireText::cut("claude-code"),
                choice: ConsentChoice::NotNow
            })
        );
        assert_eq!(
            close_reply(&id("claude-code")),
            reply(&id("claude-code"), p).unwrap()
        );
        assert_eq!(reply(&id("a"), pick(None, false)), None);
    }

    #[test]
    fn buttons_map_to_their_choice() {
        let c = |p| match reply(&id("a"), p) {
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
        assert!(q.arrive(Consent("a"), view("a", "1")).is_none());
        assert!(!q.is_waiting());
        assert!(q.arrive(Consent("a"), view("b", "2")).is_none());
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

    #[test]
    fn clear_forgets_requests_from_the_old_connection() {
        let mut q = ConsentQueue::default();
        q.arrive(Other, view("a", "1"));
        q.clear();
        assert!(q.next(true).is_none());
    }
}
