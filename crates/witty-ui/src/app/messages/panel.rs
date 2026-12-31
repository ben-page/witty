//! The Messages page of an agent's activity panel: what keeps the agent from taking part, if anything, its messages
//! ([`messages_ui`]), the lines for each agent it exchanged them with, and the switch that turns them off here.
//!
//! The lines at the bottom are in the order of the agents' ids, not of their messages, so a new message reorders no
//! button. Past a third of the page they scroll. Only the lines in view are laid out: the heights of all are kept until
//! the feed, the width, the font or the scale changes. The note above the messages scrolls too, where the page is low.

use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use egui::{
    Color32, CornerRadius, FontId, Frame, Galley, Id, Margin, Pos2, Rect, Response, RichText, Role,
    ScrollArea, Sense, StrokeKind, TextStyle, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use witty_platform::local_time;
use witty_protocol::{ClientMsg, MessagesStateView, MessagesView, TerminalId};

use super::rows::{ListFrame, ListState, Viewpoint, messages_ui, whole_pixels};
use crate::app::activity::OutputCache;
use crate::chrome::ChromeColors;
use crate::kept_text;
use crate::messages::{MessageFeed, WITTY};
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// The space above the lines at the bottom, and under the note, in points.
const FOOT_GAP: f32 = 8.0;
/// The space between two lines at the bottom, in points.
const LINE_GAP: f32 = 4.0;
/// The space above a line that names the agent of the button under it, in points.
const NAME_GAP: f32 = 4.0;
/// The part of the page the other agents' lines may take before they scroll.
const PARTNERS_SHARE: f32 = 1.0 / 3.0;
/// The part of the room above those lines that the note may take beside messages before it scrolls.
const NOTE_SHARE: f32 = 0.5;

/// What a Messages page draws from.
pub(in crate::app) struct PageFrame<'a> {
    pub(in crate::app) term: TerminalId,
    /// The messages of the terminal's agent, as its terminal tells them.
    pub(in crate::app) view: &'a MessagesView,
    pub(in crate::app) feed: &'a MessageFeed,
    pub(in crate::app) kept: &'a mut PageState,
}

/// What a Messages page keeps between frames.
#[derive(Default)]
pub(in crate::app) struct PageState {
    list: ListState,
    partners: Partners,
}

/// The agents this one exchanged messages with, and how high their lines are.
#[derive(Default)]
struct Partners {
    /// Each as this agent's party and theirs, by the other's id.
    ids: Vec<(u64, u64)>,
    /// The feed's revision `ids` is of, and whether messages were turned off here.
    of: Option<(u64, bool)>,
    /// Their heights as wide as the page, which say whether they scroll.
    page: Heights,
    /// Their heights as wide as the scroll area's content.
    content: Heights,
}

/// How high each partner's lines are, for one [`Fit`].
#[derive(Default)]
struct Heights {
    fit: Option<Fit>,
    each: Vec<f32>,
}

/// What the heights of the partners' lines depend on.
#[derive(Clone, PartialEq)]
struct Fit {
    of: Option<(u64, bool)>,
    width: f32,
    scale: f32,
    font: FontId,
    padding: Vec2,
}

impl Heights {
    /// The height of all, with the space between them.
    fn total(&self) -> f32 {
        let with_gaps = self.each.iter().map(|h| h + LINE_GAP).sum::<f32>();
        (with_gaps - LINE_GAP).max(0.0)
    }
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
    let foot = Foot {
        term: page.term,
        view: page.view,
        feed: page.feed,
        colors,
    };
    let PageState { list, partners } = &mut *page.kept;
    foot.find(partners);

    // From the bottom up: the switch, the partners, the messages, and the note at the top.
    let area = ui.available_rect_before_wrap();
    let turn_h = foot.turn(&mut Pen::measuring(ui, area.width()), &mut None);
    let turn = area.with_min_y(area.bottom() - turn_h);
    let Partners {
        ids,
        of,
        page: heights,
        ..
    } = &mut *partners;
    foot.measure(ui, area.width(), ids, *of, heights);
    let partners_h = heights.total().min(area.height() * PARTNERS_SHARE);
    let gap = if turn_h > 0.0 { LINE_GAP } else { 0.0 };
    let bottom = turn.top() - gap;
    let lines = Rect::from_x_y_ranges(area.x_range(), bottom - partners_h..=bottom);
    let mut rest = area.with_max_y((lines.top() - FOOT_GAP).max(area.top()));

    let has_messages = page.feed.of_terminal(page.term).next().is_some();
    if has_note(page.view) {
        let share = if has_messages { NOTE_SHARE } else { 1.0 };
        let most = (rest.height() * share).max(0.0);
        let shown = ui.scope_builder(UiBuilder::new().max_rect(rest), |ui| {
            ScrollArea::vertical()
                .id_salt(("witty-message-note", page.term))
                .max_height(most)
                .min_scrolled_height(0.0)
                .auto_shrink([false, true])
                .show(ui, |ui| note_ui(ui, page.view, colors, &mut ask))
        });
        let note_h = shown
            .inner
            .inner_rect
            .height()
            .min(shown.inner.content_size.y);
        rest.min.y = (rest.top() + note_h + FOOT_GAP).min(rest.bottom());
    }

    ui.scope_builder(UiBuilder::new().max_rect(rest), |ui| {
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
        if rest.height() >= ui.text_style_height(&TextStyle::Body) {
            ui.label(RichText::new(words).color(colors.dim));
        }
    });

    if !partners.ids.is_empty() {
        ui.scope_builder(UiBuilder::new().max_rect(lines), |ui| {
            foot.partners_ui(ui, partners, &mut ask);
        });
    }
    foot.turn(&mut Pen::at(ui, turn.min, area.width()), &mut ask);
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
            ui.label(
                "This agent started before messages were turned on. Start it again to use them.",
            );
            // Never beside the agent: two processes would share its session.
            ui.label(if *other_tab {
                "Close this agent, then run this in another tab:"
            } else {
                "Exit this agent, then run this here:"
            });
            Frame::new()
                .fill(colors.field)
                .inner_margin(Margin::same(6))
                .corner_radius(CornerRadius::same(4))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(command.as_str()).monospace());
                });
            if ui.button("Copy command").clicked() {
                *ask = Some(Ask::Copy(command.to_string()));
            }
        }
    }
}

/// The lines under the messages.
struct Foot<'a> {
    term: TerminalId,
    view: &'a MessagesView,
    feed: &'a MessageFeed,
    colors: &'a ChromeColors,
}

impl Foot<'_> {
    /// Brings `partners` up to date. None while messages are turned off here: nothing goes to them then. An agent that
    /// two parties turned out to be may have written to itself, and is no partner.
    fn find(&self, partners: &mut Partners) {
        let off = self.view.state == MessagesStateView::TurnedOff;
        let of = Some((self.feed.revision(), off));
        if partners.of == of {
            return;
        }
        partners.of = of;
        partners.ids.clear();
        if off {
            return;
        }
        for m in self.feed.of_terminal(self.term) {
            let (this, other) = if m.from.term == Some(self.term) {
                (m.from.id, m.to.id)
            } else {
                (m.to.id, m.from.id)
            };
            if other == WITTY || other == this {
                continue;
            }
            let ids = &mut partners.ids;
            if let Err(i) = ids.binary_search_by_key(&(other, this), |&(a, b)| (b, a)) {
                ids.insert(i, (this, other));
            }
        }
    }

    /// Makes `heights` those of the partners `ids`, which are of `of`, in lines `width` wide.
    fn measure(
        &self,
        ui: &Ui,
        width: f32,
        ids: &[(u64, u64)],
        of: Option<(u64, bool)>,
        heights: &mut Heights,
    ) {
        let fit = Some(Fit {
            of,
            width,
            scale: ui.pixels_per_point(),
            font: TextStyle::Button.resolve(ui.style()),
            padding: ui.spacing().button_padding,
        });
        if heights.fit == fit {
            return;
        }
        heights.fit = fit;
        heights.each.clear();
        let height = |&(this, other): &(u64, u64)| {
            self.partner(&mut Pen::measuring(ui, width), this, other, &mut None)
        };
        heights.each.extend(ids.iter().map(height));
    }

    /// The partners' lines, in a scroll area as high as `ui`.
    fn partners_ui(&self, ui: &mut Ui, partners: &mut Partners, ask: &mut Option<Ask>) {
        let Partners {
            ids,
            of,
            content: heights,
            ..
        } = partners;
        ScrollArea::vertical()
            .id_salt(("witty-message-partners", self.term))
            .min_scrolled_height(0.0)
            .auto_shrink(false)
            .show_viewport(ui, |ui, view| {
                let width = ui.available_width();
                self.measure(ui, width, ids, *of, heights);
                let min = ui.max_rect().min;
                let mut top = 0.0;
                for (&(this, other), height) in ids.iter().zip(&heights.each) {
                    if top < view.bottom() && top + height > view.top() {
                        let mut pen = Pen::at(ui, min + vec2(0.0, top), width);
                        self.partner(&mut pen, this, other, ask);
                    }
                    top += height + LINE_GAP;
                }
                ui.allocate_space(vec2(width, heights.total()));
            });
    }

    /// One agent's lines: Stop or Allow, or while the user is asked about it, where to answer. Their height.
    fn partner(&self, pen: &mut Pen<'_>, this: u64, other: u64, ask: &mut Option<Ask>) -> f32 {
        let name = self.feed.party(other).map_or("", |p| p.name.as_str());
        let pair = self.feed.pair(this, other);
        let id = Id::unique(("witty-message-partner", self.term, this, other));
        let ink = self.colors.text;
        if let Some(asking) = pair.and_then(|p| p.asking) {
            if asking == self.term {
                pen.wrapped(id, ("asks here", name), ink, || {
                    format!(
                        "This agent asks whether to go on with {name}. Answer in this terminal."
                    )
                });
            } else {
                pen.wrapped(id, ("asks there", name), ink, || {
                    format!("{name} asks whether to go on with this agent. Answer in its terminal.")
                });
                let whole = || format!("Go to {name}");
                if pen.button(id.with("button"), ("Go to", name), whole) {
                    *ask = Some(Ask::GoTo(asking));
                }
            }
            return pen.height();
        }
        let stopped = pair.is_some_and(|p| p.stopped);
        let verb = if stopped {
            "Allow messages"
        } else {
            "Stop messages"
        };
        let whole = || format!("{verb} with {name}");
        let clicked = if pen.fits((verb, name), whole) {
            pen.button(id.with("button"), (verb, name), whole)
        } else {
            // The button alone never says "Stop <name>", which would read as stopping the agent.
            pen.name(id, name, ink);
            pen.short_button(id.with("button"), verb, whole)
        };
        if clicked {
            *ask = Some(Ask::Send(ClientMsg::SetPairStopped {
                a: this.min(other),
                b: this.max(other),
                stopped: !stopped,
            }));
        }
        pen.height()
    }

    /// The line that turns this terminal's messages off, or on again. Its height.
    fn turn(&self, pen: &mut Pen<'_>, ask: &mut Option<Ask>) -> f32 {
        let on = match self.view.state {
            MessagesStateView::Off | MessagesStateView::NeedsRestart { .. } => return 0.0,
            MessagesStateView::On | MessagesStateView::NotYet { .. } => false,
            MessagesStateView::TurnedOff => true,
        };
        let id = Id::unique(("witty-messages-turn", self.term));
        if on {
            pen.wrapped(id, "messages off", self.colors.text, || {
                "Messages are off in this terminal.".to_owned()
            });
        }
        let (words, short) = if on {
            ("Turn on messages here", "Turn on messages")
        } else {
            ("Turn off messages here", "Turn off messages")
        };
        let whole = || words.to_owned();
        let clicked = if pen.fits(words, whole) {
            pen.button(id.with("button"), words, whole)
        } else {
            pen.short_button(id.with("button"), short, whole)
        };
        if clicked {
            let term = self.term;
            *ask = Some(Ask::Send(ClientMsg::SetTerminalMessages { term, on }));
        }
        pen.height()
    }
}

/// Puts lines under each other from a point, or only measures them. Its texts are kept ([`kept_text`]) and it makes no
/// child `Ui`, so lines that do not change allocate nothing.
struct Pen<'a> {
    ui: &'a Ui,
    /// Where the lines start, or `None` to measure only.
    min: Option<Pos2>,
    width: f32,
    font: FontId,
    /// The height of the lines so far.
    y: f32,
}

impl<'a> Pen<'a> {
    fn at(ui: &'a Ui, min: Pos2, width: f32) -> Self {
        Self {
            min: Some(min),
            ..Self::measuring(ui, width)
        }
    }

    fn measuring(ui: &'a Ui, width: f32) -> Self {
        Self {
            ui,
            min: None,
            width,
            font: TextStyle::Button.resolve(ui.style()),
            y: 0.0,
        }
    }

    fn height(&self) -> f32 {
        self.y
    }

    /// Takes the next line, `size` large; its place, unless this only measures.
    fn next(&mut self, size: Vec2) -> Option<Rect> {
        if self.y > 0.0 {
            self.y += LINE_GAP;
        }
        let y = self.y;
        self.y += whole_pixels(self.ui, size.y);
        self.min
            .map(|min| Rect::from_min_size(pos2(min.x, min.y + y), size))
    }

    /// The room for a button's text.
    fn room(&self) -> f32 {
        self.width - 2.0 * self.ui.spacing().button_padding.x
    }

    /// Whether a button has room for the text `make` builds, which `key` names.
    fn fits(&self, key: impl std::hash::Hash, make: impl FnOnce() -> String) -> bool {
        kept_text::keyed(self.ui.ctx(), key, &self.font, make)
            .size()
            .x
            <= self.room()
    }

    /// A text that wraps: `key` names it and `make` builds it.
    fn wrapped(
        &mut self,
        id: Id,
        key: impl std::hash::Hash,
        ink: Color32,
        make: impl FnOnce() -> String,
    ) {
        let galley = kept_text::wrapped(self.ui.ctx(), key, &self.font, self.width, make);
        if let Some(rect) = self.next(galley.size()) {
            let line = self.ui.interact(rect, id, Sense::hover());
            line.widget_info(|| WidgetInfo::labeled(Role::Label, true, galley.text()));
            self.ui.painter().galley(rect.min, galley, ink);
        }
    }

    /// The name of the agent that the next button is about, cut to the width.
    fn name(&mut self, id: Id, name: &str, ink: Color32) {
        self.y += NAME_GAP;
        let glyph = |c| char_width(self.ui, c, &self.font);
        let label = kept_text::cut(self.ui.ctx(), name, &self.font, self.width, glyph);
        if let Some(rect) = self.next(label.galley.size()) {
            let line = self.ui.interact(rect, id, Sense::hover());
            line.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
            if label.cut {
                whole_tooltip(&line, "name", || Some(name.into()));
            }
            self.ui.painter().galley(rect.min, label.galley, ink);
        }
    }

    /// A button that says what `whole` builds, which `key` names, cut to the room; whether it was clicked.
    fn button(&mut self, id: Id, key: impl std::hash::Hash, whole: impl Fn() -> String) -> bool {
        let glyph = |c| char_width(self.ui, c, &self.font);
        let room = self.room();
        let label = kept_text::keyed_cut(self.ui.ctx(), key, &self.font, room, glyph, &whole);
        self.put_button(id, label.galley, label.cut, whole)
    }

    /// A button that says `words`, short for what `whole` builds: its accessible name and its tooltip.
    fn short_button(&mut self, id: Id, words: &str, whole: impl Fn() -> String) -> bool {
        let label = kept_text::text(self.ui.ctx(), words, &self.font);
        self.put_button(id, label, true, whole)
    }

    fn put_button(
        &mut self,
        id: Id,
        label: Arc<Galley>,
        shortened: bool,
        whole: impl Fn() -> String,
    ) -> bool {
        let spacing = self.ui.spacing();
        let size = label.size() + 2.0 * spacing.button_padding;
        let size = size.max(vec2(0.0, spacing.interact_size.y));
        let Some(rect) = self.next(size) else {
            return false;
        };
        let resp = self.ui.interact(rect, id, Sense::click());
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, whole()));
        if shortened {
            whole_tooltip(&resp, "whole", || Some(whole().into()));
        }
        paint_button(self.ui, &resp, label);
        resp.clicked()
    }
}

/// Paints a framed button as egui's own.
fn paint_button(ui: &Ui, resp: &Response, label: Arc<Galley>) {
    let look = ui.style().interact(resp);
    let (rect, painter) = (resp.rect.expand(look.expansion), ui.painter());
    let (fill, edge) = (look.weak_bg_fill, look.bg_stroke);
    painter.rect(rect, look.corner_radius, fill, edge, StrokeKind::Inside);
    let at = resp.rect.center() - label.size() / 2.0;
    painter.galley(at, label, look.text_color());
}
