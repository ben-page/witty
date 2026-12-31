//! The keys typed into the Overview's preview: a key's text and an input method's commit, the releases owed to
//! the previewed terminal, and what the key router made of each unit (sent to the terminal, a Paste pinned to it,
//! or an Overview command).

use witty_config::{Action, Chord};
use witty_protocol::{ClientMsg, KeyEvent, KeyKind, TerminalId, WireText};

use super::PreviewState;
use crate::input::is_modifier;
use crate::input_router::Routed;
use crate::key_tags::KeyTagger;
use crate::key_units::KeyUnit;
use crate::overview::overlay::Effect;
use crate::overview::paste_pin::{PasteFor, PastePin};

impl PreviewState {
    /// Finish the held keys while the server still knows this preview.
    pub(in crate::overview) fn take_input(&mut self) -> Option<(TerminalId, Vec<KeyEvent>)> {
        // A heading can have the keyboard with no preview. Its keys also
        // end here, but no terminal is owed their releases.
        let releases = self.keys.release_all();
        self.looked_at().map(|term| (term, releases))
    }

    /// Before the first input that needs it: asks the previewed terminal to
    /// be the box's size (see [`resize_to_fit`](Self::resize_to_fit)).
    pub(in crate::overview) fn size_before_input(&mut self, effects: &mut Vec<Effect>) {
        if let Some(msg) = self.resize_to_fit() {
            effects.push(Effect::Send(msg));
        }
    }

    /// The `Resize` of the previewed terminal to the box's size when it is
    /// not, once for each fit (until its size changes). `None` with no box
    /// drawn or no screen seen yet.
    pub(in crate::overview) fn resize_to_fit(&mut self) -> Option<ClientMsg> {
        let (Some(term), Some(fit), Some(size)) = (self.term, self.fit, self.size) else {
            return None;
        };
        if fit == size || self.asked == Some((term, fit)) {
            return None;
        }
        self.asked = Some((term, fit));
        // The size to give back is the one from before the first resize.
        if self.lent.is_none_or(|(t, _)| t != term) {
            self.lent = Some((term, size));
        }
        let (cols, rows) = fit;
        Some(ClientMsg::Resize {
            term,
            cols,
            rows,
            cell_px: None,
        })
    }

    /// Types `text` into the previewed terminal as `ClientMsg::Text`, the
    /// path a key's text takes (an input method's commit).
    pub(in crate::overview) fn type_text(&mut self, text: String, effects: &mut Vec<Effect>) {
        let Some(term) = self.term else { return };
        self.typed = Some(term);
        self.size_before_input(effects);
        match WireText::try_new(text) {
            Ok(text) => {
                effects.push(Effect::Typing(term));
                effects.push(Effect::Send(ClientMsg::Text { term, text }));
            }
            Err(e) => effects.push(Effect::Notice(format!("Not typed: {e}"))),
        }
    }

    /// A release owed to the preview for `unit`, whatever the keyboard is at now.
    pub(in crate::overview) fn owed_release(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &KeyTagger,
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        self.keys.owed_release(unit, tagger, &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// One unit typed into the preview: every key is the terminal's but the
    /// `exempt` chords (the Overview's, and Manage and Paste while Witty mode is on).
    pub(in crate::overview) fn route(
        &mut self,
        unit: &KeyUnit<'_>,
        tagger: &mut KeyTagger,
        exempt: &[(Chord, Action)],
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        // Keypad multiply has no egui key event. Its repeats follow only
        // the preview that sent the press.
        if unit
            .text_keypad
            .is_some_and(|k| k.kind == KeyKind::Repeat && !self.keys.holds_text(k.key))
        {
            return;
        }
        self.keys.route(unit, tagger, exempt, &[], &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// Ends the frame: the releases of the preview's Keypad `*` presses.
    pub(in crate::overview) fn finish_frame(
        &mut self,
        tagger: &mut KeyTagger,
        pin: &mut PastePin,
        effects: &mut Vec<Effect>,
    ) {
        let mut routed = Vec::new();
        self.keys.finish_frame(tagger, &mut routed);
        self.take_routed(routed, pin, effects);
    }

    /// In the preview every key is the terminal's, but the Overview's and
    /// (while Witty mode is on) the Manage and Paste chords and Ctrl+Tab. The
    /// server's engine encodes the keys, text and paste for the terminal's
    /// modes. A press that types and text go after [`Effect::Typing`], as a
    /// pane's do after its return to the live screen; releases and modifier
    /// keys are just sent. A Paste pins the previewed terminal in `pin`; the
    /// clipboard's text goes only to it (the window returns it to the live
    /// screen as it sends it).
    fn take_routed(&mut self, routed: Vec<Routed>, pin: &mut PastePin, effects: &mut Vec<Effect>) {
        let term = self.term;
        for item in routed {
            match item {
                Routed::Action(
                    action @ (Action::OpenOverview
                    | Action::WorkspaceManager
                    | Action::AgentMessages),
                ) => {
                    effects.push(Effect::RunAction(action));
                }
                Routed::Action(Action::Paste) if term.is_some() => {
                    // Pinned now: the text may arrive after the selection moved.
                    if let Some(t) = term {
                        pin.ask(PasteFor::Preview(t));
                    }
                    effects.push(Effect::RequestPaste);
                }
                Routed::Key(event) => {
                    if let Some(term) = term {
                        if event.kind != KeyKind::Release && !is_modifier(&event) {
                            self.typed = Some(term);
                            self.size_before_input(effects);
                            effects.push(Effect::Typing(term));
                        }
                        effects.push(Effect::Send(ClientMsg::Key { term, event }));
                    }
                }
                Routed::Text(text) => self.type_text(text, effects),
                Routed::Paste(text) => {
                    // Only into the terminal it was asked for, still
                    // previewed; otherwise dropped.
                    // A pin for the search box is not ours: the overlay sends
                    // such a paste to the box before it reaches here, and
                    // this leaves the pin alone.
                    if let Some(PasteFor::Preview(t)) = pin.to() {
                        pin.clear();
                        if term == Some(t) {
                            self.typed = Some(t);
                            self.size_before_input(effects);
                            effects.push(Effect::Paste { term: t, text });
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mirror::test_views::update;
    use crate::term_view::TermView;

    /// A preview synced to a box smaller than its terminal, then undrawn. The window skips
    /// `sync_shown` without a box, and no key reaches an undrawn preview, so this drives the
    /// state directly: it must not ask for the old fit.
    #[test]
    fn an_undrawn_preview_forgets_its_fit() {
        let term = TerminalId(9);
        let mut u = update(9, 1);
        u.cols = 400;
        u.rows = 24;
        let mut screen = TermView::default();
        screen.apply(&u);
        let mut p = PreviewState::new(Some(term));
        let mut effects = Vec::new();
        p.follow(Some(term), "t", &mut effects);
        p.sync_shown(Some(&screen), (53, 32), true);
        p.set_drawn(false, &mut effects);
        effects.clear();
        p.size_before_input(&mut effects);
        assert!(effects.is_empty(), "{effects:?}");
    }
}
