//! The chosen conversation on the Messages page: the two agents' names with the button that stops their messages, the
//! messages, and while the user is asked about the two, a note with the way to the terminal that asks.
//!
//! In one column a button leads back to the list. A page too low for the parts scrolls as a whole, the messages in it at
//! most [`LOW_H`] high.

use egui::{
    Color32, CornerRadius, FontId, Frame, Id, Rect, Role, ScrollArea, Sense, Ui, UiBuilder,
};
use egui::{UiStackInfo, Vec2, WidgetInfo, pos2, vec2};
use witty_protocol::{ClientMsg, PairView, TerminalId};

use super::super::foot::{Pen, go_to, stop_words, turn_pair};
use super::super::panel::Ask;
use super::super::rows::{HEAD_SIZE, ListFrame, ListState, Viewpoint, messages_ui};
use super::Sources;
use super::list::Entry;
use super::naming::{names, whole_names};
use crate::app::activity::OutputCache;
use crate::chrome::{ChromeColors, medium};
use crate::kept_text;
use crate::messages::MessageFeed;
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// The space inside the conversation's card, in points, and in a narrow one.
const PAD: Vec2 = vec2(16.0, 14.0);
const NARROW_PAD: Vec2 = vec2(10.0, 10.0);
/// A card narrower than this is narrow, in points.
const NARROW: f32 = 300.0;
/// The space between the names, the messages and the note, in points.
const GAP: f32 = 12.0;
/// The space between two controls, in points.
const SPACE: f32 = 8.0;
/// The space inside the note, in points.
const NOTE_PAD: Vec2 = vec2(12.0, 9.0);
/// The note's text takes at least this width beside its button, in points; with less, the button is under it.
const NOTE_LEAST: f32 = 170.0;
/// The least height of the messages, in points; without room for it the page scrolls as a whole.
const LEAST_H: f32 = 40.0;
/// The height of the messages in a page that scrolls as a whole, in points.
const LOW_H: f32 = 64.0;
/// The size of the names, in points.
const NAMES_SIZE: f32 = 13.5;

const BACK: &str = "All conversations";

/// What the conversation keeps between frames.
#[derive(Default)]
pub(super) struct Talk {
    /// Whose messages `list` stands in.
    of: Option<(u64, u64)>,
    list: ListState,
}

/// What the conversation draws from.
pub(super) struct TalkFrame<'a, 's> {
    pub(super) sources: &'a Sources<'s>,
    pub(super) outputs: &'a mut OutputCache,
    /// It has the place of the list, so it leads back to it.
    pub(super) one_column: bool,
}

/// What tells egui the card's fill, which messages fade into where they scroll out of it.
pub(super) fn card_stack(colors: &ChromeColors) -> UiStackInfo {
    UiStackInfo::default().with_frame(Frame::NONE.fill(colors.card))
}

/// Draws `entry`'s conversation in `ui`; whether the user wants the list back.
pub(super) fn talk_ui(
    ui: &mut Ui,
    entry: &Entry,
    talk: &mut Talk,
    f: &mut TalkFrame<'_, '_>,
    ask: &mut Option<Ask>,
) -> bool {
    let ends = Some((entry.a, entry.b));
    if talk.of != ends {
        *talk = Talk {
            of: ends,
            list: ListState::default(),
        };
    }
    let rect = ui.max_rect();
    let card = f.sources.colors.card;
    ui.painter().rect_filled(rect, CornerRadius::same(9), card);
    let pad = if rect.width() < NARROW {
        NARROW_PAD
    } else {
        PAD
    };
    let inner = rect.shrink2(pad);
    if !inner.is_positive() {
        return false;
    }
    let others = Parts::of(ui, entry, f, inner.width()).others();
    if inner.height() >= others + LEAST_H {
        let height = inner.height() - others;
        return parts_ui(ui, inner, height, entry, talk, f, ask).0;
    }
    let low = UiBuilder::new()
        .max_rect(inner)
        .scope_id(Id::unique(("witty-low-conversation", ends)));
    ui.scope_builder(low, |ui| {
        ui.shrink_clip_rect(inner);
        ScrollArea::vertical()
            .auto_shrink(false)
            .min_scrolled_height(0.0)
            .show(ui, |ui| {
                let at = Rect::from_min_size(ui.max_rect().min, vec2(ui.available_width(), 0.0));
                let (back, height) = parts_ui(ui, at, LOW_H, entry, talk, f, ask);
                ui.allocate_space(vec2(at.width(), height));
                back
            })
            .inner
    })
    .inner
}

/// The parts from the top of `at`, as wide as it, with the messages `list_h` high; whether the user wants the list back,
/// and how high all are.
fn parts_ui(
    ui: &mut Ui,
    at: Rect,
    list_h: f32,
    entry: &Entry,
    talk: &mut Talk,
    f: &mut TalkFrame<'_, '_>,
    ask: &mut Option<Ask>,
) -> (bool, f32) {
    let s = f.sources;
    let parts = Parts::of(ui, entry, f, at.width());
    let back = parts.head.ui(ui, at.min, entry, s, ask);
    let list = Rect::from_min_size(
        at.min + vec2(0.0, parts.head.height + GAP),
        vec2(at.width(), list_h),
    );
    // The card's own de-emphasised text.
    let colors = ChromeColors {
        dim: s.colors.card_dim,
        ..*s.colors
    };
    let list_at = UiBuilder::new()
        .max_rect(list)
        .scope_id(Id::unique(("witty-conversation-messages", talk.of)));
    ui.scope_builder(list_at, |ui| {
        ui.shrink_clip_rect(list);
        let mut frame = ListFrame {
            feed: s.feed,
            list: &mut talk.list,
            outputs: &mut *f.outputs,
            today: s.today,
        };
        let messages = s.feed.conversation(entry.a, entry.b);
        let out = messages_ui(ui, messages, Viewpoint::Pair, &colors, &mut frame);
        if let Some(id) = out.discard {
            *ask = Some(Ask::Send(ClientMsg::DiscardMessage { id }));
        }
    });
    if let Some(note) = &parts.note {
        note.ui(ui, pos2(at.left(), list.bottom() + GAP), s, ask);
    }
    (back, parts.others() + list_h)
}

/// The parts beside the messages, laid out for one width.
struct Parts<'a> {
    head: Head,
    note: Option<Note<'a>>,
}

impl<'a> Parts<'a> {
    fn of(ui: &Ui, entry: &Entry, f: &TalkFrame<'_, 'a>, width: f32) -> Self {
        let pair = f.sources.feed.pair(entry.a, entry.b);
        Self {
            head: Head::of(ui, entry, f.sources.feed, f.one_column, width),
            note: pair.and_then(|pair| Note::of(ui, entry, pair, f.sources.feed, width)),
        }
    }

    /// The height of all but the messages.
    fn others(&self) -> f32 {
        let note = self.note.as_ref().map_or(0.0, |n| n.size.y + GAP);
        self.head.height + GAP + note
    }
}

/// The names and the buttons above the messages. They share a line where they fit, beside the list; else the buttons are
/// above the names, and under each other where those don't fit.
struct Head {
    width: f32,
    /// Where the button back to the list is, from the head's top left.
    back: Option<Rect>,
    /// Where the button that stops or allows is. An agent that wrote to itself has none.
    stop: Option<Rect>,
    stopped: bool,
    /// Where the names are.
    names: Rect,
    height: f32,
}

impl Head {
    fn of(ui: &Ui, entry: &Entry, feed: &MessageFeed, one_column: bool, width: f32) -> Self {
        let pen = Pen::measuring(ui, width);
        let stopped = feed.pair(entry.a, entry.b).is_some_and(|p| p.stopped);
        let words = stop_words(stopped);
        let stop = (entry.a != entry.b).then(|| pen.button_size(words, || words.to_owned()));
        let line = ui.spacing().interact_size.y;
        let on_the_right =
            |size: Vec2, top: f32| Rect::from_min_size(pos2((width - size.x).max(0.0), top), size);
        let (back, stop, names_at) = if one_column {
            let back =
                Rect::from_min_size(egui::Pos2::ZERO, pen.button_size(BACK, || BACK.to_owned()));
            let mut top = back.bottom();
            let stop = stop.map(|size| {
                let beside = back.right() + SPACE + size.x <= width;
                let at = if beside {
                    on_the_right(size, 0.0)
                } else {
                    Rect::from_min_size(pos2(0.0, back.bottom() + SPACE), size)
                };
                top = top.max(at.bottom());
                at
            });
            let names = Rect::from_min_size(pos2(0.0, top + SPACE), vec2(width, line));
            (Some(back), stop, names)
        } else {
            let least = names(ui, feed, entry, &medium(NAMES_SIZE), f32::INFINITY);
            let beside = stop.map_or(width, |size| width - size.x - SPACE);
            if least.0.size().x <= beside {
                let line = stop.map_or(line, |size| size.y);
                let names = Rect::from_min_size(egui::Pos2::ZERO, vec2(beside, line));
                (None, stop.map(|size| on_the_right(size, 0.0)), names)
            } else {
                let top = stop.map_or(0.0, |size| size.y + SPACE);
                let names = Rect::from_min_size(pos2(0.0, top), vec2(width, line));
                (None, stop.map(|size| on_the_right(size, 0.0)), names)
            }
        };
        let detail = if entry.detail.is_empty() {
            0.0
        } else {
            HEAD_SIZE * 1.4
        };
        Self {
            width,
            back,
            stop,
            stopped,
            names: names_at,
            height: names_at.bottom() + detail,
        }
    }

    /// Draws it from `min`; whether the user wants the list back.
    fn ui(
        &self,
        ui: &Ui,
        min: egui::Pos2,
        entry: &Entry,
        s: &Sources<'_>,
        ask: &mut Option<Ask>,
    ) -> bool {
        let id = Id::unique(("witty-conversation-head", entry.a, entry.b));
        let pen = |at: Rect| Pen::at(ui, min + at.min.to_vec2(), self.width);
        let names_at = self.names.translate(min.to_vec2());
        let line = ui.interact(names_at, id.with("names"), Sense::hover());
        line.widget_info(|| WidgetInfo::labeled(Role::Heading, true, whole_names(s.feed, entry)));
        let font = medium(NAMES_SIZE);
        let (galley, cut) = names(ui, s.feed, entry, &font, names_at.width());
        if cut {
            whole_tooltip(&line, "names", || Some(whole_names(s.feed, entry).into()));
        }
        let y = names_at.center().y - galley.size().y / 2.0;
        let at = pos2(names_at.left(), y);
        ui.painter().galley(at, galley, s.colors.strong);
        if !entry.detail.is_empty() {
            let font = FontId::proportional(HEAD_SIZE);
            let glyph = |c| char_width(ui, c, &font);
            let detail = kept_text::cut(ui.ctx(), &entry.detail, &font, self.width, glyph);
            let at = pos2(min.x, names_at.bottom());
            ui.painter().galley(at, detail.galley, s.colors.card_dim);
        }
        if let Some(at) = self.stop {
            let words = stop_words(self.stopped);
            let whole = || format!("{words} between {}", whole_names(s.feed, entry));
            if pen(at).short_button(id.with("stop"), words, whole) {
                *ask = Some(turn_pair(entry.a, entry.b, self.stopped));
            }
        }
        self.back
            .is_some_and(|at| pen(at).button(id.with("back"), BACK, || BACK.to_owned()))
    }
}

/// The note under the messages while the user is asked about the two agents. The question is answered in the terminal
/// that asks, so its button leads there.
struct Note<'a> {
    asking: TerminalId,
    /// The agent in that terminal.
    name: &'a str,
    /// How many messages the two exchanged without the user, if that is why.
    count: Option<u32>,
    size: Vec2,
    /// Where its text starts and how wide it is.
    text: (Vec2, f32),
    button: Rect,
}

/// What the note says.
fn question(name: &str, count: Option<u32>) -> String {
    let why = match count {
        Some(1) => "1 message without you.".to_owned(),
        Some(n) => format!("{n} messages without you."),
        None => "Witty may have lost your last answer.".to_owned(),
    };
    format!("{why} {name} is asking whether to continue.")
}

impl<'a> Note<'a> {
    fn of(
        ui: &Ui,
        entry: &Entry,
        pair: &PairView,
        feed: &'a MessageFeed,
        width: f32,
    ) -> Option<Self> {
        let asking = pair.asking?;
        let parties = [entry.a, entry.b].map(|id| feed.party(id));
        let mut parties = parties.into_iter().flatten();
        let name = parties
            .find(|p| p.term == Some(asking))
            .map_or("An agent", |p| p.name.as_str());
        let inner = (width - 2.0 * NOTE_PAD.x).max(1.0);
        let button = Pen::measuring(ui, inner).button_size(("Go to", name), || go_to(name));
        let beside = inner - button.x - GAP;
        let is_beside = beside >= NOTE_LEAST;
        let text_w = if is_beside { beside } else { inner };
        let mut pen = Pen::measuring(ui, text_w);
        let count = pair.without_user;
        pen.wrapped(
            Id::NULL,
            ("question", name, count),
            Color32::default(),
            || question(name, count),
        );
        let text_h = pen.height();
        let (height, text_top, button_at) = if is_beside {
            let height = text_h.max(button.y);
            let at = pos2(inner - button.x, (height - button.y) / 2.0);
            (height, (height - text_h) / 2.0, at)
        } else {
            (text_h + SPACE + button.y, 0.0, pos2(0.0, text_h + SPACE))
        };
        Some(Self {
            asking,
            name,
            count,
            size: vec2(width, height + 2.0 * NOTE_PAD.y),
            text: (NOTE_PAD + vec2(0.0, text_top), text_w),
            button: Rect::from_min_size(button_at + NOTE_PAD, button),
        })
    }

    fn ui(&self, ui: &Ui, min: egui::Pos2, s: &Sources<'_>, ask: &mut Option<Ask>) {
        let id = Id::unique(("witty-conversation-question", self.asking));
        let rect = Rect::from_min_size(min, self.size);
        let fill = s.colors.scope_fill;
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
        let (at, width) = self.text;
        let key = ("question", self.name, self.count);
        Pen::at(ui, min + at, width).wrapped(id, key, s.colors.scope_text, || {
            question(self.name, self.count)
        });
        let width = self.size.x - 2.0 * NOTE_PAD.x;
        let mut pen = Pen::at(ui, min + self.button.min.to_vec2(), width).primary(s.colors);
        if pen.button(id.with("go"), ("Go to", self.name), || go_to(self.name)) {
            *ask = Some(Ask::GoTo(self.asking));
        }
    }
}
