//! The Messages page of an agent's activity panel: what keeps the agent from taking part, if anything, its messages
//! ([`messages_ui`]), the lines for each agent it exchanged them with, and the switch that turns them off here.
//!
//! The lines at the bottom are in the order of the agents' ids, not of their messages, so a new message reorders no
//! button. Past a third of the page they scroll. Only the lines in view are laid out: the heights of all are kept until
//! the feed, the width, the font or the scale changes. The note above the messages scrolls too, where the page is low.
//! A page too low for its parts scrolls as a whole, with the note in full.

use std::time::{Duration, UNIX_EPOCH};

use egui::{
    CornerRadius, Frame, Id, Margin, Rect, RichText, ScrollArea, TextStyle, Ui, UiBuilder, pos2,
    vec2,
};
use witty_platform::local_time;
use witty_protocol::{ClientMsg, MessagesStateView, MessagesView, TerminalId};

use super::foot::{Foot, LINE_GAP, Partners, Pen};
use super::rows::{ListFrame, ListState, Viewpoint, messages_ui};
use crate::app::activity::OutputCache;
use crate::chrome::ChromeColors;
use crate::messages::MessageFeed;

/// The space above the lines at the bottom, and under the note, in points.
const FOOT_GAP: f32 = 8.0;
/// The part of the page the other agents' lines may take before they scroll.
const PARTNERS_SHARE: f32 = 1.0 / 3.0;
/// The part of the room above those lines that the note may take beside messages before it scrolls.
const NOTE_SHARE: f32 = 0.5;
/// The least height of the messages, and of the note above them, in points: about a line. A page without room for it
/// scrolls as a whole.
const LEAST_H: f32 = 24.0;
/// Most height of the messages, and of the partners' lines, in a page that scrolls as a whole, in points.
const LOW_H: f32 = 64.0;

/// What a Messages page draws from.
pub(in crate::app) struct PageFrame<'a> {
    pub(in crate::app) term: TerminalId,
    /// The messages of the terminal's agent, as its terminal tells them.
    pub(in crate::app) view: &'a MessagesView,
    pub(in crate::app) feed: &'a MessageFeed,
    pub(in crate::app) kept: &'a mut PageState,
}

impl PageFrame<'_> {
    fn has_messages(&self) -> bool {
        self.feed.of_terminal(self.term).next().is_some()
    }
}

/// What a Messages page keeps between frames.
#[derive(Default)]
pub(in crate::app) struct PageState {
    list: ListState,
    partners: Partners,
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

/// The page, in the rest of `ui`; it scrolls as a whole where that is too low for its parts. `now` is in milliseconds
/// since the Unix epoch.
pub(in crate::app) fn page_ui(
    ui: &mut Ui,
    page: &mut PageFrame<'_>,
    colors: &ChromeColors,
    outputs: &mut OutputCache,
    now: u64,
) -> Option<Ask> {
    let area = ui.available_rect_before_wrap();
    let foot = Foot::of(page, colors);
    foot.find(&mut page.kept.partners);
    let has_messages = page.has_messages();
    let has_note = has_note(page.view);

    // From the bottom up: the switch, the partners, the messages, and the note at the top.
    let turn_h = foot.turn(&mut Pen::measuring(ui, area.width()), &mut None);
    let share = if page.kept.partners.ids.is_empty() {
        0.0
    } else {
        PARTNERS_SHARE
    };
    let note_least = if has_note { LEAST_H + FOOT_GAP } else { 0.0 };
    let others = turn_h + LINE_GAP + FOOT_GAP + note_least + LEAST_H;
    if area.height() * (1.0 - share) < others {
        return ScrollArea::vertical()
            .id_salt(("witty-low-messages", page.term))
            .auto_shrink(false)
            .min_scrolled_height(0.0)
            .show(ui, |ui| low_page_ui(ui, page, colors, outputs, now))
            .inner;
    }
    let turn = area.with_min_y(area.bottom() - turn_h);
    let partners_h = foot.partners_height(ui, area.width(), &mut page.kept.partners);
    let gap = if turn_h > 0.0 { LINE_GAP } else { 0.0 };
    let bottom = turn.top() - gap;
    let top = bottom - partners_h.min(area.height() * PARTNERS_SHARE);
    let partners = Rect::from_x_y_ranges(area.x_range(), top..=bottom);
    let mut list = area.with_max_y(top - FOOT_GAP);

    let mut ask = None;
    if has_note {
        let share = if has_messages { NOTE_SHARE } else { 1.0 };
        let shown = ui.scope_builder(UiBuilder::new().max_rect(list), |ui| {
            ScrollArea::vertical()
                .id_salt(("witty-message-note", page.term))
                .max_height(list.height() * share)
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| note_ui(ui, page.view, colors, &mut ask))
        });
        let shown = shown.inner;
        let note_h = shown.inner_rect.height().min(shown.content_size.y);
        list.min.y = (list.top() + note_h + FOOT_GAP).min(list.bottom());
    }
    let places = Places {
        list,
        partners,
        turn,
    };
    let asked = parts_ui(ui, &places, page, colors, outputs, now);
    ask.or(asked)
}

/// The page in a `ui` that scrolls, as high as its parts need: from the top down, the whole note, and the messages and
/// the partners each at most [`LOW_H`] high.
pub(in crate::app) fn low_page_ui(
    ui: &mut Ui,
    page: &mut PageFrame<'_>,
    colors: &ChromeColors,
    outputs: &mut OutputCache,
    now: u64,
) -> Option<Ask> {
    let foot = Foot::of(page, colors);
    foot.find(&mut page.kept.partners);
    let mut ask = None;
    if has_note(page.view) {
        note_ui(ui, page.view, colors, &mut ask);
    }
    let (min, width) = (ui.cursor().min, ui.available_width());
    let under = |top: f32, height: f32| Rect::from_min_size(pos2(min.x, top), vec2(width, height));
    let line_h = ui.text_style_height(&TextStyle::Body);
    let list = under(min.y, if page.has_messages() { LOW_H } else { line_h });
    let partners_h = foot.partners_height(ui, width, &mut page.kept.partners);
    let partners = under(list.bottom() + FOOT_GAP, partners_h.min(LOW_H));
    let turn_h = foot.turn(&mut Pen::measuring(ui, width), &mut None);
    let turn = under(partners.bottom() + LINE_GAP, turn_h);
    let places = Places {
        list,
        partners,
        turn,
    };
    let asked = parts_ui(ui, &places, page, colors, outputs, now);
    ui.advance_cursor_after_rect(list.union(turn));
    ask.or(asked)
}

/// Where the parts under the note are.
struct Places {
    list: Rect,
    partners: Rect,
    turn: Rect,
}

/// The messages, the partners and the switch, each in its place. The lists' ids don't depend on `ui`: the page and the
/// panel around it start to scroll in a low pane, and each list keeps its place then.
fn parts_ui(
    ui: &mut Ui,
    places: &Places,
    page: &mut PageFrame<'_>,
    colors: &ChromeColors,
    outputs: &mut OutputCache,
    now: u64,
) -> Option<Ask> {
    let mut ask = None;
    let foot = Foot::of(page, colors);
    let has_messages = page.has_messages();
    let PageState { list, partners } = &mut *page.kept;
    let list_at = UiBuilder::new()
        .max_rect(places.list)
        .scope_id(Id::unique(("witty-message-list", page.term)));
    ui.scope_builder(list_at, |ui| {
        if has_messages {
            let mut f = ListFrame {
                feed: page.feed,
                list,
                outputs,
                today: local_time(UNIX_EPOCH + Duration::from_millis(now)),
            };
            let messages = page.feed.of_terminal(page.term);
            let view = Viewpoint::Terminal(page.term);
            if let Some(id) = messages_ui(ui, messages, view, colors, &mut f).discard {
                ask = Some(Ask::Send(ClientMsg::DiscardMessage { id }));
            }
            return;
        }
        let words = if !page.feed.is_loaded() {
            "Loading…"
        } else if matches!(page.view.state, MessagesStateView::NeedsRestart { .. }) {
            // The note above says why there are none.
            return;
        } else {
            "No messages yet."
        };
        if places.list.height() >= ui.text_style_height(&TextStyle::Body) {
            ui.label(RichText::new(words).color(colors.dim));
        }
    });
    if !partners.ids.is_empty() {
        let partners_at = UiBuilder::new()
            .max_rect(places.partners)
            .scope_id(Id::unique(("witty-message-partner-list", page.term)));
        ui.scope_builder(partners_at, |ui| {
            foot.partners_ui(ui, partners, &mut ask);
        });
    }
    foot.turn(
        &mut Pen::at(ui, places.turn.min, places.turn.width()),
        &mut ask,
    );
    ask
}

/// Whether something keeps the agent from exchanging messages that the page's top explains.
fn has_note(view: &MessagesView) -> bool {
    match view.state {
        MessagesStateView::Off | MessagesStateView::On | MessagesStateView::TurnedOff => false,
        MessagesStateView::NotYet { .. } | MessagesStateView::NeedsRestart { .. } => true,
    }
}

/// Why the agent exchanges no messages now, and what to do about it.
fn note_ui(ui: &mut Ui, view: &MessagesView, colors: &ChromeColors, ask: &mut Option<Ask>) {
    match &view.state {
        MessagesStateView::Off | MessagesStateView::On | MessagesStateView::TurnedOff => {}
        MessagesStateView::NotYet { why } => {
            ui.label(why.as_str());
        }
        MessagesStateView::NeedsRestart { command, other_tab } => {
            restart_ui(ui, command, *other_tab, colors, ask);
        }
    }
}

/// How to start an agent again that was running when messages were turned on: where to run `command`, and a button that
/// copies it.
pub(super) fn restart_ui(
    ui: &mut Ui,
    command: &str,
    other_tab: bool,
    colors: &ChromeColors,
    ask: &mut Option<Ask>,
) {
    ui.label("This agent started before messages were turned on. Start it again to use them.");
    // Never beside the agent: two processes would share its session.
    ui.label(if other_tab {
        "Close this agent, then run this in another tab:"
    } else {
        "Exit this agent, then run this in the same tab:"
    });
    Frame::new()
        .fill(colors.field)
        .inner_margin(Margin::same(6))
        .corner_radius(CornerRadius::same(4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(command).monospace());
        });
    if ui.button("Copy command").clicked() {
        *ask = Some(Ask::Copy(command.to_string()));
    }
}
