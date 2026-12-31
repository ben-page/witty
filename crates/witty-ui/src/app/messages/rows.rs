//! A list of messages, oldest first: for each one a line with who, when and how far it has come, then its text, which
//! wraps and can be selected.
//!
//! Only the messages in view are laid out, by the same cache and selection as a command's output
//! ([`OutputCache::message_ui`]). The others count as their height when last laid out at this width, or as an estimate
//! from their length. While the user has not scrolled up, the list stands at its end and the estimates change nothing
//! seen. Scrolled up, the topmost message in view that was laid out keeps its place when a height above it changes or a
//! message above it goes: this frame draws the list where it belongs, and the next one's scroll offset follows (the
//! scroll bar lags by that frame).
//!
//! A message that holds a selection is drawn out of view too, or it would lose it.

use std::time::{Duration, UNIX_EPOCH};

use egui::{
    Color32, FontId, Galley, Pos2, Rect, Response, Role, ScrollArea, Sense, Stroke, StrokeKind,
    TextStyle, Ui, WidgetInfo, pos2, vec2,
};
use std::sync::Arc;
use witty_platform::{LocalTime, local_time};
use witty_protocol::{AgentMessageView, DeliveryView, TerminalId};

use crate::app::activity::{OutputCache, OutputId, message_text};
use crate::chrome::{ChromeColors, EDGE_W, medium};
use crate::kept_text::{self, CutText};
use crate::messages::{MessageFeed, is_unread, state_text, state_words};
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// The size of a message's first line, in points.
pub(super) const HEAD_SIZE: f32 = 12.5;
/// The size of the Discard button's text, in points.
const BUTTON_SIZE: f32 = 11.0;
/// The space between the parts of a message's first line, in points.
const HEAD_GAP: f32 = 8.0;
/// The space between a message's first line and its text, in points.
const TEXT_GAP: f32 = 2.0;
/// The space between two messages, in points.
const GAP: f32 = 13.0;
/// A list narrower than this gives the name a line of its own, in points.
const NARROW: f32 = 220.0;
/// The same where the time names the program too, in points.
const NARROW_PAIR: f32 = 300.0;
/// The space inside the Discard button, beside its text, in points.
const BUTTON_PAD: f32 = 5.0;

const DISCARD: &str = "Discard";
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// From where a list of messages is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::app) enum Viewpoint {
    /// From the agent in a terminal: "To" and "From" the other.
    Terminal(TerminalId),
    /// From outside: each message names who wrote it.
    Pair,
}

impl Viewpoint {
    /// The terminal whose panel this is.
    fn place(self) -> Option<TerminalId> {
        match self {
            Self::Terminal(term) => Some(term),
            Self::Pair => None,
        }
    }

    /// What names message `id`'s text here.
    fn text_id(self, id: u64) -> OutputId {
        let place = self.place();
        OutputId::Message { place, id }
    }

    /// What a message's first line starts with, before the name it is about, and that name.
    fn who(self, m: &AgentMessageView) -> (&'static str, &str) {
        match self {
            Self::Terminal(term) if m.from.term == Some(term) => ("To ", &m.to.name),
            Self::Terminal(_) => ("From ", &m.from.name),
            Self::Pair => ("", &m.from.name),
        }
    }

    /// The program that wrote `m`, where the time names it.
    fn program(self, m: &AgentMessageView) -> &str {
        match self {
            Self::Terminal(_) => "",
            Self::Pair => &m.from.agent,
        }
    }
}

/// What a list reads and what it keeps between frames.
pub(in crate::app) struct ListFrame<'a> {
    pub(in crate::app) feed: &'a MessageFeed,
    pub(in crate::app) list: &'a mut ListState,
    pub(in crate::app) outputs: &'a mut OutputCache,
    /// Now, where the user is: a message of another day shows its date.
    pub(in crate::app) today: Option<LocalTime>,
}

/// What a click in the list asked for.
#[derive(Debug, Default, PartialEq, Eq)]
pub(in crate::app) struct MessagesOutcome {
    /// The unread message to discard.
    pub(in crate::app) discard: Option<u64>,
}

/// Where a list stands, and how high its messages are.
#[derive(Default)]
pub(in crate::app) struct ListState {
    slots: Vec<Slot>,
    /// The last frame's `slots`, kept for its room.
    before: Vec<Slot>,
    /// The width and scale the heights are for.
    fit: Option<(f32, f32)>,
    /// The user scrolled away from the end, so new messages move nothing.
    scrolled_up: bool,
    /// The scroll offset the next frame takes, when this one drew the list elsewhere than at its own.
    next: Option<f32>,
}

/// One message's place in the list.
#[derive(Clone, Copy)]
struct Slot {
    id: u64,
    top: f32,
    /// With the space under it.
    height: f32,
    /// `height` is as laid out, not estimated.
    laid_out: bool,
    size: TextSize,
}

/// What a text's height is estimated from.
#[derive(Clone, Copy)]
struct TextSize {
    lines: usize,
    bytes: usize,
}

impl TextSize {
    fn of(text: &str) -> Self {
        Self {
            lines: 1 + text.bytes().filter(|&b| b == b'\n').count(),
            bytes: text.len(),
        }
    }

    /// The rows the text fills at `columns` characters a row, about.
    #[expect(clippy::cast_precision_loss, reason = "a message is at most 16 KiB")]
    fn rows(self, columns: f32) -> f32 {
        self.lines as f32 + (self.bytes as f32 / columns).floor()
    }
}

/// Where a frame drew the list.
struct Drawn {
    /// The scroll offset it drew for.
    top: f32,
    /// The view's own scroll offset.
    view_top: f32,
    /// The height of all messages.
    total: f32,
}

/// Draws `messages`, oldest first, as high as `ui`: the newest at the bottom, following new ones unless the user has
/// scrolled up. `f` is what the list reads and keeps.
pub(in crate::app) fn messages_ui<'a>(
    ui: &mut Ui,
    messages: impl Iterator<Item = &'a AgentMessageView> + Clone,
    viewpoint: Viewpoint,
    colors: &ChromeColors,
    f: &mut ListFrame<'_>,
) -> MessagesOutcome {
    let mut out = MessagesOutcome::default();
    // Not animated: see `output_ui`.
    let mut area = ScrollArea::vertical()
        .id_salt(("witty-messages", viewpoint))
        .auto_shrink(false)
        // egui's least height would run past a low page's room for the list.
        .min_scrolled_height(0.0)
        .animated(false);
    if let Some(offset) = f.list.next.take() {
        area = area.vertical_scroll_offset(offset);
    }
    let shown = area.show_viewport(ui, |ui, view| {
        let mut rows = Rows {
            viewpoint,
            colors,
            f,
            body: TextStyle::Body.resolve(ui.style()),
            width: ui.available_width(),
        };
        rows.list(ui, messages, view, &mut out)
    });
    // What the user scrolled by in this frame counts from where the list was drawn.
    let drawn = shown.inner;
    let end = (drawn.total - shown.inner_rect.height()).max(0.0);
    let from = drawn.view_top.clamp(0.0, end);
    let mut offset = shown.state.unclamped_offset().y;
    let moved = (offset - from).abs() > 0.01;
    if (drawn.top - from).abs() > 0.01 {
        offset = (drawn.top + offset - from).clamp(0.0, end);
        f.list.next = Some(offset);
        ui.ctx().request_repaint();
    }
    f.list.scrolled_up = offset < end - 1.0 && (f.list.scrolled_up || moved);
    out
}

/// One frame of a list.
struct Rows<'a, 'f> {
    viewpoint: Viewpoint,
    colors: &'a ChromeColors,
    f: &'a mut ListFrame<'f>,
    /// The font of the texts.
    body: FontId,
    width: f32,
}

impl Rows<'_, '_> {
    fn list<'m>(
        &mut self,
        ui: &mut Ui,
        messages: impl Iterator<Item = &'m AgentMessageView> + Clone,
        view: Rect,
        out: &mut MessagesOutcome,
    ) -> Drawn {
        self.take(ui, messages.clone());
        let anchor = self.anchor(view);
        let kept = self.f.outputs.selected_message(self.viewpoint.place());
        let in_view = |s: &Slot, top: f32| {
            s.top < top + view.height() && s.top + s.height > top || kept == Some(s.id)
        };
        // Laying a message out can bring others into view, each of them once.
        let (top, total) = loop {
            let mut total = 0.0;
            for s in &mut self.f.list.slots {
                s.top = total;
                total += s.height;
            }
            let end = (total - view.height()).max(0.0);
            let top = anchor.map_or(end, |(i, was)| {
                (view.top() + self.f.list.slots[i].top - was).clamp(0.0, end)
            });
            let mut changed = false;
            for (i, m) in messages.clone().enumerate() {
                let slot = self.f.list.slots[i];
                if !in_view(&slot, top) {
                    continue;
                }
                let height = self.height(ui, m);
                changed |= (height - slot.height).abs() > 0.01;
                self.f.list.slots[i] = Slot {
                    height,
                    laid_out: true,
                    ..slot
                };
            }
            if !changed {
                break (top, total);
            }
        };
        let origin = ui.max_rect().min + vec2(0.0, view.top() - top);
        for (i, m) in messages.enumerate() {
            let slot = self.f.list.slots[i];
            if in_view(&slot, top) {
                let min = origin + vec2(0.0, slot.top);
                let size = vec2(self.width, slot.height - GAP);
                let view = Rect::from_min_size(pos2(0.0, top - slot.top), view.size());
                if self.message(ui, m, Rect::from_min_size(min, size), view) {
                    out.discard = Some(m.id);
                }
            }
        }
        ui.allocate_space(vec2(self.width, total));
        Drawn {
            top,
            view_top: view.top(),
            total,
        }
    }

    /// Makes the slots those of `messages`, each with the height it had, or an estimate for a new one or a new width.
    fn take<'m>(&mut self, ui: &Ui, messages: impl Iterator<Item = &'m AgentMessageView>) {
        let list = &mut *self.f.list;
        std::mem::swap(&mut list.slots, &mut list.before);
        list.slots.clear();
        let fit = Some((self.width, ui.pixels_per_point()));
        let fits = list.fit == fit;
        list.fit = fit;
        let (advance, row_h) = ui
            .ctx()
            .fonts_mut(|f| (f.glyph_width(&self.body, 'n'), f.row_height(&self.body)));
        let columns = (self.width / advance.max(0.1)).max(1.0);
        let mut before = list.before.iter().peekable();
        for m in messages {
            while before.next_if(|s| s.id < m.id).is_some() {}
            let had = before.next_if(|s| s.id == m.id);
            let size = had.map_or_else(|| TextSize::of(&m.text), |s| s.size);
            let slot = had.copied().filter(|_| fits).unwrap_or(Slot {
                id: m.id,
                top: 0.0,
                height: whole_pixels(
                    ui,
                    HEAD_SIZE * 1.2 + TEXT_GAP + size.rows(columns) * row_h + GAP,
                ),
                laid_out: false,
                size,
            });
            list.slots.push(slot);
        }
    }

    /// The message that keeps its place on screen, as its index and where its top was: the first in view that was laid
    /// out, else the first in view. `None` while the list stands at its end.
    fn anchor(&self, view: Rect) -> Option<(usize, f32)> {
        let list = &*self.f.list;
        if !list.scrolled_up {
            return None;
        }
        let index = |s: &Slot| {
            let i = list.slots.binary_search_by_key(&s.id, |n| n.id).ok()?;
            Some((i, s.top))
        };
        let from = list
            .before
            .partition_point(|s| s.top + s.height <= view.top());
        let seen = &list.before[from..];
        let laid_out = seen
            .iter()
            .take_while(|s| s.top < view.bottom())
            .filter(|s| s.laid_out);
        laid_out.chain(seen).find_map(index)
    }

    /// How high `m` is, with the space under it.
    fn height(&mut self, ui: &Ui, m: &AgentMessageView) -> f32 {
        let head = Head::of(ui, m, self);
        let id = self.viewpoint.text_id(m.id);
        let text = message_text(self.f.feed, m);
        let outputs = &mut *self.f.outputs;
        let text = outputs.message_height(ui, self.width, id, text, &self.body);
        whole_pixels(ui, head.height() + TEXT_GAP + text + GAP)
    }

    /// Draws `m` in `rect`, `view` of it (from its top left) shown; whether its Discard was clicked. No child `Ui`: each
    /// allocates.
    fn message(&mut self, ui: &mut Ui, m: &AgentMessageView, rect: Rect, view: Rect) -> bool {
        let head = Head::of(ui, m, self);
        let below = vec2(0.0, head.height() + TEXT_GAP);
        let discard = head.ui(ui, rect.min, m, self);
        let rect = Rect::from_min_max(rect.min + below, rect.max);
        let id = self.viewpoint.text_id(m.id);
        let text = message_text(self.f.feed, m);
        let outputs = &mut *self.f.outputs;
        let at = (rect, view.translate(-below));
        outputs.message_ui(ui, at, id, text, &self.body);
        discard
    }
}

/// `height` up to the next pixel. egui rounds where a scrolled content starts, so with whole heights a corrected one
/// moves no text by a fraction.
pub(super) fn whole_pixels(ui: &Ui, height: f32) -> f32 {
    let ppp = ui.pixels_per_point();
    (height * ppp).ceil() / ppp
}

/// The lines above a message's text, laid out: the name, the time and the state, and Discard on an unread message. They
/// share a line where they fit. In a narrow list the name has the first line; a state that does not fit beside the time
/// has a line of its own, wrapped.
struct Head {
    name: CutText,
    time: Arc<Galley>,
    state: Arc<Galley>,
    ink: Color32,
    discard: Option<Arc<Galley>>,
    line_h: f32,
    narrow: bool,
    /// The state is under the time.
    state_below: bool,
}

impl Head {
    fn of(ui: &Ui, m: &AgentMessageView, rows: &Rows<'_, '_>) -> Self {
        let ctx = ui.ctx();
        let width = rows.width;
        let font = FontId::proportional(HEAD_SIZE);
        let at = local_time(UNIX_EPOCH + Duration::from_millis(m.at_unix_ms));
        let program = rows.viewpoint.program(m);
        let time = kept_text::keyed(
            ctx,
            ("message time", at, rows.f.today, program),
            &font,
            || {
                let time = at.map_or_else(String::new, |at| time_text(at, rows.f.today));
                if program.is_empty() {
                    time
                } else {
                    format!("{program} · {time}")
                }
            },
        );
        let words = ("message state", state_words(&m.state));
        let state = kept_text::keyed(ctx, words, &font, || state_text(&m.state));
        let button = FontId::proportional(BUTTON_SIZE);
        let discard = is_unread(&m.state).then(|| kept_text::text(ctx, DISCARD, &button));
        let button_w = discard
            .as_ref()
            .map_or(0.0, |g| g.size().x + 2.0 * BUTTON_PAD + HEAD_GAP);

        let strong = medium(HEAD_SIZE);
        let (to, name) = rows.viewpoint.who(m);
        let who = |room: f32| {
            let glyph = |c| char_width(ui, c, &strong);
            kept_text::keyed_cut(ctx, ("message who", to, name), &strong, room, glyph, || {
                format!("{to}{name}")
            })
        };
        let narrow = width
            < match rows.viewpoint {
                Viewpoint::Terminal(_) => NARROW,
                Viewpoint::Pair => NARROW_PAIR,
            };
        let beside_time = time.size().x + HEAD_GAP + state.size().x;
        let (name, state_below) = if narrow {
            (who(width - button_w), beside_time > width)
        } else {
            let rest = HEAD_GAP + beside_time + button_w;
            let failed = matches!(m.state, DeliveryView::Failed(_));
            // Only a failure is long: a short state cuts the name rather than take a line.
            if failed && who(f32::INFINITY).width + rest > width {
                (who(width - HEAD_GAP - time.size().x), true)
            } else {
                (who(width - rest), false)
            }
        };
        let state = if state_below {
            kept_text::wrapped(ctx, words, &font, width, || state_text(&m.state))
        } else {
            state
        };
        let ink = match &m.state {
            DeliveryView::NotSent => rows.colors.status_text.needs_you,
            DeliveryView::Failed(_) => rows.colors.status_text.failed,
            DeliveryView::Waiting | DeliveryView::Notified | DeliveryView::Read => rows.colors.dim,
        };
        Self {
            line_h: name.galley.size().y.max(time.size().y),
            name,
            time,
            state,
            ink,
            discard,
            narrow,
            state_below,
        }
    }

    fn height(&self) -> f32 {
        let lines = if self.narrow { 2.0 } else { 1.0 };
        let below = if self.state_below {
            self.state.size().y
        } else {
            0.0
        };
        lines * self.line_h + below
    }

    /// Draws the lines of `m` from `min`; whether Discard was clicked.
    fn ui(self, ui: &Ui, min: Pos2, m: &AgentMessageView, rows: &Rows<'_, '_>) -> bool {
        let right = min.x + rows.width;
        let colors = rows.colors;
        let rect = Rect::from_min_size(min, vec2(rows.width, self.height()));
        let line = ui.interact(rect, ui.scope_id().with(("head", m.id)), Sense::hover());
        let (to, name) = rows.viewpoint.who(m);
        line.widget_info(|| {
            let (time, state) = (self.time.text(), state_text(&m.state));
            WidgetInfo::labeled(Role::Label, true, format!("{to}{name}, {time}, {state}"))
        });
        if self.name.cut {
            whole_tooltip(&line, m.id, || Some(name.into()));
        }
        // Every font of a line on one centre.
        let put = |x: f32, line: f32, galley: &Arc<Galley>, ink: Color32| {
            let y = min.y + (line + 0.5) * self.line_h - galley.size().y / 2.0;
            ui.painter().galley(pos2(x, y), Arc::clone(galley), ink);
        };
        put(min.x, 0.0, &self.name.galley, colors.strong);
        let (second, time_x) = if self.narrow {
            (1.0, min.x)
        } else {
            (0.0, min.x + self.name.galley.size().x + HEAD_GAP)
        };
        put(time_x, second, &self.time, colors.dim);
        let mut button_right = right;
        if self.state_below {
            let y = min.y + (second + 1.0) * self.line_h;
            ui.painter().galley(pos2(min.x, y), self.state, self.ink);
        } else {
            let x = right - self.state.size().x;
            put(x, second, &self.state, self.ink);
            if !self.narrow {
                button_right = x - HEAD_GAP;
            }
        }
        let Some(label) = self.discard else {
            return false;
        };
        let size = vec2(label.size().x + 2.0 * BUTTON_PAD, self.line_h);
        let rect = Rect::from_min_size(pos2(button_right - size.x, min.y), size);
        let says = if to == "To " { "to" } else { "from" };
        let resp = discard_button(ui, rect, m.id, label, colors);
        resp.widget_info(|| {
            WidgetInfo::labeled(
                Role::Button,
                true,
                format!("Discard the message {says} {name}"),
            )
        });
        resp.clicked()
    }
}

/// Message `message`'s Discard button in `rect`: an edge around its text, filled under the pointer.
fn discard_button(
    ui: &Ui,
    rect: Rect,
    message: u64,
    label: Arc<Galley>,
    colors: &ChromeColors,
) -> Response {
    let id = ui.scope_id().with(("discard", message));
    let resp = ui.interact(rect, id, Sense::click());
    let (fill, ink) = if resp.hovered() {
        (colors.hover, colors.text)
    } else {
        (Color32::TRANSPARENT, colors.dim)
    };
    let edge = if resp.has_focus() {
        colors.accent
    } else {
        colors.field_edge
    };
    let painter = ui.painter();
    let stroke = Stroke::new(EDGE_W, edge);
    painter.rect(rect, 4, fill, stroke, StrokeKind::Inside);
    painter.galley(rect.center() - label.size() / 2.0, label, ink);
    resp
}

/// The time `at` as a message shows it: "9:58", with its date ([`date_text`]) when that is not `today`'s: "28 Dec, 9:58".
fn time_text(at: LocalTime, today: Option<LocalTime>) -> String {
    let time = format!("{}:{:02}", at.hour, at.minute);
    match date_text(at, today) {
        Some(date) => format!("{date}, {time}"),
        None => time,
    }
}

/// The time `at` where room is short: "9:58", or of another day than `today` only its date.
pub(super) fn short_time_text(at: LocalTime, today: Option<LocalTime>) -> String {
    date_text(at, today).unwrap_or_else(|| format!("{}:{:02}", at.hour, at.minute))
}

/// The date of `at` unless it is `today`'s: "28 Dec", with its year when that differs too.
fn date_text(at: LocalTime, today: Option<LocalTime>) -> Option<String> {
    let date = |t: LocalTime| (t.year, t.month, t.day);
    let today = today.filter(|&t| date(t) != date(at))?;
    let month = MONTHS.get(usize::from(at.month) - 1).unwrap_or(&"");
    Some(if today.year == at.year {
        format!("{} {month}", at.day)
    } else {
        format!("{} {month} {}", at.day, at.year)
    })
}

#[cfg(test)]
mod tests {
    use witty_protocol::{PartyView, WireName, WireText};

    use super::*;

    #[test]
    fn a_first_line_names_the_other_agent_or_the_writer() {
        let party = |id, name, agent| PartyView {
            id,
            name: WireName::cut(name),
            agent: WireName::cut(agent),
            term: Some(TerminalId::from(id)),
        };
        let m = AgentMessageView {
            id: 1,
            from: party(1, "Dashboards", "Claude Code"),
            to: party(2, "Price API", "Codex"),
            text: WireText::cut("Hello"),
            at_unix_ms: 0,
            state: DeliveryView::Read,
        };
        let seen = |v: Viewpoint| (v.who(&m), v.program(&m));
        let from = |id| Viewpoint::Terminal(TerminalId::from(id));
        assert_eq!(seen(from(1_u64)), (("To ", "Price API"), ""));
        assert_eq!(seen(from(2)), (("From ", "Dashboards"), ""));
        assert_eq!(seen(Viewpoint::Pair), (("", "Dashboards"), "Claude Code"));
    }

    #[test]
    fn a_time_names_its_day_unless_it_is_today() {
        let at = LocalTime {
            year: 2026,
            month: 12,
            day: 28,
            hour: 9,
            minute: 5,
        };
        let on = |year, month, day| {
            Some(LocalTime {
                year,
                month,
                day,
                hour: 23,
                minute: 0,
            })
        };
        assert_eq!(time_text(at, on(2026, 12, 28)), "9:05");
        assert_eq!(time_text(at, on(2026, 12, 29)), "28 Dec, 9:05");
        assert_eq!(time_text(at, on(2027, 12, 28)), "28 Dec 2026, 9:05");
        assert_eq!(time_text(at, None), "9:05");
        assert_eq!(short_time_text(at, on(2026, 12, 28)), "9:05");
        assert_eq!(short_time_text(at, on(2026, 12, 29)), "28 Dec");
        assert_eq!(short_time_text(at, on(2027, 12, 28)), "28 Dec 2026");
    }
}
