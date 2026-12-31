//! The Messages page of an agent's activity panel: what keeps the agent from taking part, if anything, its messages
//! ([`messages_ui`]), a line for each agent it exchanged them with, and the switch that turns them off here.
//!
//! The lines at the bottom are in the order of the agents' ids, not of their messages, so a new message reorders no
//! button. Past a third of the page they scroll.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use egui::{
    Align, Button, Color32, CornerRadius, Frame, Galley, Layout, Margin, Response, RichText, Role,
    ScrollArea, Sense, TextStyle, Ui, UiBuilder, WidgetInfo, vec2,
};
use witty_platform::local_time;
use witty_protocol::{ClientMsg, MessagesStateView, MessagesView, TerminalId};

use super::rows::{ListFrame, ListState, Viewpoint, messages_ui};
use crate::app::activity::OutputCache;
use crate::chrome::ChromeColors;
use crate::kept_text;
use crate::messages::{MessageFeed, WITTY};
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// The space above the lines at the bottom, in points.
const FOOT_GAP: f32 = 8.0;
/// The part of the page the other agents' lines may take before they scroll.
const PARTNERS_SHARE: f32 = 1.0 / 3.0;
/// Most height of the command that restarts an agent, in points; a longer one scrolls.
const COMMAND_MAX_H: f32 = 90.0;

/// What a Messages page draws from.
pub(in crate::app) struct PageFrame<'a> {
    pub(in crate::app) term: TerminalId,
    /// The messages of the terminal's agent, as its terminal tells them.
    pub(in crate::app) view: &'a MessagesView,
    pub(in crate::app) feed: &'a MessageFeed,
    pub(in crate::app) list: &'a mut ListState,
}

/// What a click on the page asked for.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::app) enum Ask {
    /// To tell the server this.
    Send(ClientMsg),
    /// To show this terminal, wherever it is.
    GoTo(TerminalId),
    /// To put this on the clipboard.
    Copy(String),
}

/// The page, in the rest of `ui`; `now` is in milliseconds since the Unix epoch.
pub(in crate::app) fn page_ui(
    ui: &mut Ui,
    page: &mut PageFrame<'_>,
    colors: &ChromeColors,
    outputs: &mut OutputCache,
    now: u64,
) -> Option<Ask> {
    let mut ask = None;
    note_ui(ui, page.view, colors, &mut ask);

    let foot = Foot {
        term: page.term,
        view: page.view,
        feed: page.feed,
        colors,
    };
    let partners = foot.partners();
    let partners_h = measured(ui, |ui| foot.partners_ui(ui, &partners, &mut None));
    let most = ui.max_rect().height() * PARTNERS_SHARE;
    let turn_h = measured(ui, |ui| foot.turn_ui(ui, &mut None));
    let spacing = ui.spacing().item_spacing.y;
    let foot_h = partners_h.min(most) + turn_h + FOOT_GAP + 3.0 * spacing;

    let size = vec2(
        ui.available_width(),
        (ui.available_height() - foot_h).max(0.0),
    );
    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
        ui.set_min_size(size);
        if !page.feed.is_loaded() {
            ui.label(RichText::new("Loading…").color(colors.dim));
        } else if page.feed.of_terminal(page.term).next().is_none() {
            // The note above says why there are none.
            if !matches!(page.view.state, MessagesStateView::NeedsRestart { .. }) {
                ui.label(RichText::new("No messages yet.").color(colors.dim));
            }
        } else {
            let mut f = ListFrame {
                feed: page.feed,
                list: page.list,
                outputs,
                today: local_time(UNIX_EPOCH + Duration::from_millis(now)),
            };
            let messages = page.feed.of_terminal(page.term);
            let view = Viewpoint::Terminal(page.term);
            if let Some(id) = messages_ui(ui, messages, view, colors, &mut f).discard {
                ask = Some(Ask::Send(ClientMsg::DiscardMessage { id }));
            }
        }
    });

    ui.add_space(FOOT_GAP);
    ScrollArea::vertical()
        .id_salt(("witty-message-partners", page.term))
        .max_height(most)
        .auto_shrink([false, true])
        .show(ui, |ui| foot.partners_ui(ui, &partners, &mut ask));
    foot.turn_ui(ui, &mut ask);
    ask
}

/// How high `add` draws in `ui`: drawn once unseen, in a child that takes no input.
fn measured(ui: &mut Ui, add: impl FnOnce(&mut Ui)) -> f32 {
    let mut child = ui.new_child(
        UiBuilder::new()
            .layout(Layout::top_down(Align::Min))
            .sizing_pass()
            .invisible(),
    );
    add(&mut child);
    child.min_rect().height()
}

/// Why the agent exchanges no messages now, and what to do about it.
fn note_ui(ui: &mut Ui, view: &MessagesView, colors: &ChromeColors, ask: &mut Option<Ask>) {
    match &view.state {
        MessagesStateView::Off | MessagesStateView::On | MessagesStateView::TurnedOff => return,
        MessagesStateView::NotYet { why } => {
            ui.label(why.as_str());
        }
        MessagesStateView::NeedsRestart { command, other_tab } => {
            ui.label(
                "This agent started before messages were turned on. Start it again to use them.",
            );
            ui.label(if *other_tab {
                "This one keeps running, so run this in another tab:"
            } else {
                "Exit it, then run this here:"
            });
            Frame::new()
                .fill(colors.field)
                .inner_margin(Margin::same(6))
                .corner_radius(CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ScrollArea::vertical()
                        .id_salt("witty-restart-command")
                        .max_height(COMMAND_MAX_H)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.label(RichText::new(command.as_str()).monospace())
                        });
                });
            if ui.button("Copy command").clicked() {
                *ask = Some(Ask::Copy(command.to_string()));
            }
        }
    }
    ui.add_space(FOOT_GAP);
}

/// The lines under the messages.
struct Foot<'a> {
    term: TerminalId,
    view: &'a MessagesView,
    feed: &'a MessageFeed,
    colors: &'a ChromeColors,
}

impl Foot<'_> {
    /// The agents this one exchanged messages with, each as this one's party and theirs, by the other's id. None while
    /// messages are turned off here: nothing goes to them then.
    fn partners(&self) -> Vec<(u64, u64)> {
        if self.view.state == MessagesStateView::TurnedOff {
            return Vec::new();
        }
        let ends = self.feed.of_terminal(self.term).map(|m| {
            if m.from.term == Some(self.term) {
                (m.from.id, m.to.id)
            } else {
                (m.to.id, m.from.id)
            }
        });
        let mut partners = Vec::new();
        for ends in ends.filter(|&(_, other)| other != WITTY) {
            if let Err(i) = partners.binary_search_by_key(&(ends.1, ends.0), |&(a, b)| (b, a)) {
                partners.insert(i, ends);
            }
        }
        partners
    }

    fn partners_ui(&self, ui: &mut Ui, partners: &[(u64, u64)], ask: &mut Option<Ask>) {
        for &(this, other) in partners {
            ui.push_id((this, other), |ui| self.partner_ui(ui, this, other, ask));
        }
    }

    /// One agent's line: Stop or Allow, or while the user is asked about it, where to answer.
    fn partner_ui(&self, ui: &mut Ui, this: u64, other: u64, ask: &mut Option<Ask>) {
        let name = self.feed.party(other).map_or("", |p| p.name.as_str());
        let pair = self.feed.pair(this, other);
        if let Some(asking) = pair.and_then(|p| p.asking) {
            if asking == self.term {
                wrapped_line(ui, ("asks here", name), self.colors.text, || {
                    format!(
                        "This agent asks whether to go on with {name}. Answer in this terminal."
                    )
                });
            } else {
                wrapped_line(ui, ("asks there", name), self.colors.text, || {
                    format!("{name} asks whether to go on with this agent. Answer in its terminal.")
                });
                if named_button(ui, ["Go to "; 2], name).clicked() {
                    *ask = Some(Ask::GoTo(asking));
                }
            }
            return;
        }
        let stopped = pair.is_some_and(|p| p.stopped);
        let words = if stopped {
            ["Allow messages with ", "Allow "]
        } else {
            ["Stop messages with ", "Stop "]
        };
        if named_button(ui, words, name).clicked() {
            *ask = Some(Ask::Send(ClientMsg::SetPairStopped {
                a: this.min(other),
                b: this.max(other),
                stopped: !stopped,
            }));
        }
    }

    /// The line that turns this terminal's messages off, or on again.
    fn turn_ui(&self, ui: &mut Ui, ask: &mut Option<Ask>) {
        let on = match self.view.state {
            MessagesStateView::Off | MessagesStateView::NeedsRestart { .. } => return,
            MessagesStateView::On | MessagesStateView::NotYet { .. } => false,
            MessagesStateView::TurnedOff => true,
        };
        if on {
            ui.label("Messages are off in this terminal.");
        }
        let words = if on {
            ["Turn on messages here", "Turn on here"]
        } else {
            ["Turn off messages here", "Turn off here"]
        };
        if named_button(ui, words, "").clicked() {
            let term = self.term;
            *ask = Some(Ask::Send(ClientMsg::SetTerminalMessages { term, on }));
        }
    }
}

/// A line of text that wraps, laid out once: `key` names it and `make` builds it.
fn wrapped_line(
    ui: &mut Ui,
    key: impl std::hash::Hash,
    ink: Color32,
    make: impl FnOnce() -> String,
) {
    let font = TextStyle::Body.resolve(ui.style());
    let galley: Arc<Galley> = kept_text::wrapped(ui.ctx(), key, &font, ui.available_width(), make);
    let (rect, resp) = ui.allocate_exact_size(galley.size(), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, galley.text()));
    ui.painter().galley(rect.min, Arc::clone(&galley), ink);
}

/// A button that says `words` and `name`; the short words where the long ones do not fit, so two buttons still differ by
/// their names, and that cut to the room there is. Its accessible name and its tooltip have the whole.
fn named_button(ui: &mut Ui, [words, short]: [&str; 2], name: &str) -> Response {
    let font = TextStyle::Button.resolve(ui.style());
    let room = ui.available_width() - 2.0 * ui.spacing().button_padding.x;
    let whole = || format!("{words}{name}");
    let glyph = |c| char_width(ui, c, &font);
    let label = kept_text::keyed_cut(ui.ctx(), (words, name), &font, room, glyph, whole);
    let shortened = label.cut;
    let label = if shortened {
        let make = || format!("{short}{name}");
        kept_text::keyed_cut(ui.ctx(), (short, name), &font, room, glyph, make)
    } else {
        label
    };
    let resp = ui.add(Button::new(label.galley));
    ui.ctx()
        .accesskit_node_builder(resp.id, |node| node.set_label(whole()));
    if shortened {
        whole_tooltip(&resp, words, || Some(whole().into()));
    }
    resp
}
