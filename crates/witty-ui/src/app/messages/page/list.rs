//! The conversations of the Messages page, newest first, and under them the agents that cannot take part yet.
//!
//! The rows are built when the feed, the Overview's view or the search changes, not each frame, and only those in view
//! are laid out. Two conversations that read the same get a second name: the agents' programs, else where they are, else
//! their ids. The chosen conversation is kept by its two agents, so it stays chosen when the order changes, and in view
//! if it was.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontId, Galley, Id, Rect, Role, ScrollArea, Sense, Stroke, TextStyle,
    Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use std::time::{Duration, UNIX_EPOCH};
use witty_core::messaging::clean_name;
use witty_platform::local_time;
use witty_protocol::{
    AgentMessageView, DeliveryView, MessagesStateView, OverviewView, PartyView, TerminalId,
};

use super::super::panel::{Ask, restart_ui};
use super::super::rows::{HEAD_SIZE, short_time_text};
use super::Sources;
use crate::chrome::ChromeColors;
use crate::kept_text;
use crate::messages::{Conversation, MessageFeed, WITTY, state_words};
use crate::overview::terminal_title;
use crate::tabs::char_width;
use crate::uncut::whole_tooltip;

/// A row's height, and the space under it, in points.
const ROW_H: f32 = 54.0;
const ROW_GAP: f32 = 4.0;
/// The space beside a row's texts, in points.
const PAD: f32 = 12.0;
/// The least space between a row's text and what is at its right end, in points.
const GAP: f32 = 8.0;
/// The space above the agents that cannot take part, in points.
const BLOCKED_GAP: f32 = 8.0;
/// The space under what to do for one of them, in points.
const HOW_GAP: f32 = 10.0;
/// The most of a message's start that is laid out for a row, in characters.
const START: usize = 240;

/// What stands between two agents' names.
const BETWEEN: &str = " ↔ ";

/// Two agents that exchanged messages, as the list shows them.
pub(super) struct Entry {
    /// The party with the smaller id.
    pub(super) a: u64,
    /// The party with the greater id.
    pub(super) b: u64,
    /// The newest message between them.
    last: u64,
    /// What tells them from another two of the same names, or nothing.
    pub(super) detail: String,
}

impl Entry {
    fn ends(&self) -> (u64, u64) {
        (self.a, self.b)
    }
}

/// An agent that cannot exchange messages now.
struct Blocked {
    term: TerminalId,
    name: String,
    state: MessagesStateView,
}

/// What the rows were built from.
#[derive(Clone, Copy, PartialEq)]
struct Built {
    revision: u64,
    view: Option<u64>,
}

/// The list and where it stands.
#[derive(Default)]
pub(super) struct Conversations {
    built: Option<Built>,
    entries: Vec<Entry>,
    blocked: Vec<Blocked>,
    chosen: Option<(u64, u64)>,
    /// What is searched for, in lower case.
    needle: String,
    /// While something is searched for, each message's text in lower case, and the feed's generation they are of.
    lower: HashMap<u64, String>,
    lower_of: u64,
    /// How far the list was scrolled and how high it was, in the last frame.
    offset: f32,
    height: f32,
    /// The next frame scrolls to the chosen row.
    reveal: bool,
    /// The agent whose way to start again is shown, and how high that was.
    how: Option<(TerminalId, f32)>,
}

impl Conversations {
    /// Whether no conversation is listed.
    pub(super) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(super) fn is_searching(&self) -> bool {
        !self.needle.is_empty()
    }

    /// The chosen conversation, if it is listed.
    pub(super) fn chosen(&self) -> Option<&Entry> {
        self.entries.get(self.chosen_row()?)
    }

    fn chosen_row(&self) -> Option<usize> {
        let chosen = self.chosen?;
        self.entries.iter().position(|e| e.ends() == chosen)
    }

    /// Chooses the conversation `down` rows further down and `up` rows further up.
    pub(super) fn step(&mut self, down: usize, up: usize) {
        if down == up || self.entries.is_empty() {
            return;
        }
        let row = self.chosen_row().unwrap_or(0) + down;
        let row = row.saturating_sub(up).min(self.entries.len() - 1);
        self.chosen = Some(self.entries[row].ends());
        self.reveal = true;
    }

    /// Builds the rows again if what they are built from changed: `feed`, the Overview's `view` or the search `query`.
    pub(super) fn refresh(
        &mut self,
        feed: &MessageFeed,
        view: Option<(&OverviewView, u64)>,
        query: &str,
    ) {
        let searched = query.trim();
        // Compared without building the lower case one: a settled frame allocates nothing here.
        let same = searched
            .chars()
            .flat_map(char::to_lowercase)
            .eq(self.needle.chars());
        let built = Some(Built {
            revision: feed.revision(),
            view: view.map(|v| v.1),
        });
        if same && self.built == built {
            return;
        }
        if !same {
            self.needle = searched.chars().flat_map(char::to_lowercase).collect();
            self.offset = 0.0;
            self.reveal = true;
        }
        self.built = built;
        let was_in_view = self.chosen_row().is_some_and(|i| {
            let top = row_top(i);
            top + ROW_H > self.offset && top < self.offset + self.height
        });
        let view = view.map(|v| v.0);
        self.find(feed, view);
        self.find_blocked(view);
        if self.chosen_row().is_none()
            && let Some(newest) = self.entries.first()
        {
            self.chosen = Some(newest.ends());
        }
        self.reveal |= was_in_view;
    }

    /// The conversations that match the search. Witty's own messages are part of none: they tell one agent what became
    /// of its messages.
    fn find(&mut self, feed: &MessageFeed, view: Option<&OverviewView>) {
        let hits = self.hits(feed);
        let is_hit = |c: &Conversation<'_>| {
            let named = |p: &PartyView| lower(&p.name).contains(&self.needle);
            let texts = |hits: &HashSet<(u64, u64)>| hits.contains(&(c.a.id, c.b.id));
            hits.as_ref()
                .is_none_or(|hits| named(c.a) || named(c.b) || texts(hits))
        };
        let mut all = feed.conversations();
        all.retain(|c| c.a.id != WITTY);
        let details = details(&all, view);
        self.entries = all
            .iter()
            .zip(details)
            .filter(|(c, _)| is_hit(c))
            .map(|(c, detail)| Entry {
                a: c.a.id,
                b: c.b.id,
                last: c.last.id,
                detail,
            })
            .collect();
    }

    /// The two ends of each message whose text matches the search, or `None` without one.
    fn hits(&mut self, feed: &MessageFeed) -> Option<HashSet<(u64, u64)>> {
        if self.needle.is_empty() {
            self.lower = HashMap::new();
            return None;
        }
        if self.lower_of != feed.generation() {
            self.lower_of = feed.generation();
            self.lower.clear();
        }
        self.lower.retain(|&id, _| feed.message(id).is_some());
        let hits = feed.messages().filter_map(|m| {
            let text = self.lower.entry(m.id).or_insert_with(|| lower(&m.text));
            let ends = (m.from.id.min(m.to.id), m.from.id.max(m.to.id));
            text.contains(&self.needle).then_some(ends)
        });
        Some(hits.collect())
    }

    /// The agents that cannot take part now, in the Overview's order.
    fn find_blocked(&mut self, view: Option<&OverviewView>) {
        self.blocked.clear();
        for tab in view
            .iter()
            .flat_map(|v| &v.workspaces)
            .flat_map(|w| &w.tabs)
        {
            for t in &tab.terminals {
                let Some(agent) = &t.view.agent else { continue };
                match agent.messages.state {
                    MessagesStateView::NeedsRestart { .. } | MessagesStateView::NotYet { .. } => {}
                    MessagesStateView::Off
                    | MessagesStateView::On
                    | MessagesStateView::TurnedOff => continue,
                }
                let name = clean_name(&terminal_title(t, &tab.title));
                if lower(&name).contains(&self.needle) {
                    self.blocked.push(Blocked {
                        term: t.view.id,
                        name,
                        state: agent.messages.state.clone(),
                    });
                }
            }
        }
        let shown = self.how.map(|h| h.0);
        if !self.blocked.iter().any(|b| Some(b.term) == shown) {
            self.how = None;
        }
    }

    /// Draws the list in `ui`; whether a conversation was clicked, which is the chosen one then.
    pub(super) fn ui(&mut self, ui: &mut Ui, s: &Sources<'_>, ask: &mut Option<Ask>) -> bool {
        let mut area = ScrollArea::vertical()
            .id_salt("witty-conversations")
            .auto_shrink(false)
            .min_scrolled_height(0.0)
            .animated(false);
        if std::mem::take(&mut self.reveal)
            && let Some(row) = self.chosen_row()
        {
            let top = row_top(row);
            let least = top + ROW_H - ui.available_height();
            area = area.vertical_scroll_offset(self.offset.min(top).max(least).max(0.0));
        }
        let shown = area.show_viewport(ui, |ui, view| self.rows(ui, view, s, ask));
        self.offset = shown.state.clamped_offset().y;
        self.height = shown.inner_rect.height();
        shown.inner
    }

    fn rows(&mut self, ui: &mut Ui, view: Rect, s: &Sources<'_>, ask: &mut Option<Ask>) -> bool {
        let (min, width) = (ui.max_rect().min, ui.available_width());
        let in_view = |top: f32, height: f32| top < view.bottom() && top + height > view.top();
        let place =
            |top: f32, height: f32| Rect::from_min_size(min + vec2(0.0, top), vec2(width, height));
        let mut clicked = None;
        let chosen = self.chosen;
        for (i, entry) in self.entries.iter().enumerate() {
            let top = row_top(i);
            if in_view(top, ROW_H) {
                let is_chosen = chosen == Some(entry.ends());
                if row_ui(ui, place(top, ROW_H), entry, is_chosen, s) {
                    clicked = Some(entry.ends());
                }
            }
        }
        let mut top = row_top(self.entries.len());
        if !self.entries.is_empty() && !self.blocked.is_empty() {
            top += BLOCKED_GAP;
        }
        let mut turned = None;
        for agent in &self.blocked {
            let is_shown = self.how.is_some_and(|h| h.0 == agent.term);
            if in_view(top, ROW_H) && blocked_ui(ui, place(top, ROW_H), agent, is_shown, s.colors) {
                turned = Some((!is_shown).then_some((agent.term, 0.0)));
            }
            top += ROW_H;
            if let Some((_, height)) = self.how.as_mut().filter(|_| is_shown) {
                let how = place(top, *height);
                // Its height is known once it was drawn.
                if *height == 0.0 || in_view(top, *height) {
                    let drawn = how_ui(ui, how, agent, s.colors, ask);
                    if (drawn - *height).abs() > 0.1 {
                        *height = drawn;
                        ui.ctx().request_repaint();
                    }
                }
                top += *height + HOW_GAP;
            }
        }
        if let Some(how) = turned {
            self.how = how;
            ui.ctx().request_repaint();
        }
        ui.allocate_space(vec2(width, top));
        if clicked.is_some() {
            self.chosen = clicked;
        }
        clicked.is_some()
    }
}

#[expect(clippy::cast_precision_loss, reason = "the server keeps few messages")]
fn row_top(row: usize) -> f32 {
    row as f32 * (ROW_H + ROW_GAP)
}

fn lower(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

/// For each conversation what tells it from the others of the same names: nothing where no other has them, else the
/// first that differs among them all of the programs, the places and the ids.
fn details(all: &[Conversation<'_>], view: Option<&OverviewView>) -> Vec<String> {
    let mut same: HashMap<(&str, &str), Vec<usize>> = HashMap::new();
    for (i, c) in all.iter().enumerate() {
        let (a, b) = (c.a.name.as_str(), c.b.name.as_str());
        same.entry((a.min(b), a.max(b))).or_default().push(i);
    }
    let mut details = vec![String::new(); all.len()];
    let both = |a: String, b: String| format!("{a}{BETWEEN}{b}");
    let program = |p: &PartyView| p.agent.to_string();
    let place = |p: &PartyView| place(p, view);
    let id = |p: &PartyView| format!("agent {}", p.id);
    let kinds: [&dyn Fn(&PartyView) -> String; 3] = [&program, &place, &id];
    for rows in same.into_values().filter(|rows| rows.len() > 1) {
        for kind in kinds {
            let named = rows.iter().map(|&i| both(kind(all[i].a), kind(all[i].b)));
            let named: Vec<String> = named.collect();
            let differ = named.iter().collect::<HashSet<_>>().len() == rows.len();
            for (&i, name) in rows.iter().zip(named) {
                details[i] = name;
            }
            if differ {
                break;
            }
        }
    }
    details
}

/// Where `party`'s terminal is: its workspace and the number of its tab.
fn place(party: &PartyView, view: Option<&OverviewView>) -> String {
    let Some(term) = party.term else {
        return "closed".to_owned();
    };
    for ws in view.iter().flat_map(|v| &v.workspaces) {
        let holds = |t: &witty_protocol::OverviewTab| t.terminals.iter().any(|t| t.view.id == term);
        if let Some(tab) = ws.tabs.iter().position(holds) {
            return format!("{}, tab {}", ws.name, tab + 1);
        }
    }
    "elsewhere".to_owned()
}

/// The names of `entry`'s two agents in one line, each cut to its share of `room`; whether anything was cut.
pub(super) fn names(
    ui: &Ui,
    feed: &MessageFeed,
    entry: &Entry,
    font: &FontId,
    room: f32,
) -> (Arc<Galley>, bool) {
    let name = |id| feed.party(id).map_or("", |p| p.name.as_str());
    let (a, b) = (name(entry.a), name(entry.b));
    let key = ("conversation names", a, b, room.to_bits());
    let galley = kept_text::keyed(ui.ctx(), key, font, || {
        let glyph = |c| char_width(ui, c, font);
        let width = |text: &str| text.chars().map(glyph).sum::<f32>();
        let both = room - width(BETWEEN);
        let mut line = String::new();
        crate::elide::elide_into(a, (both - width(b)).max(both / 2.0), glyph, &mut line);
        line.push_str(BETWEEN);
        crate::elide::elide_into(b, (both - width(a)).max(both / 2.0), glyph, &mut line);
        line
    });
    let rest = galley.text().strip_prefix(a);
    let whole = rest.and_then(|r| r.strip_prefix(BETWEEN)) == Some(b);
    (galley, !whole)
}

/// Both names in full.
pub(super) fn whole_names(feed: &MessageFeed, entry: &Entry) -> String {
    let name = |id| feed.party(id).map_or("", |p| p.name.as_str());
    format!("{}{BETWEEN}{}", name(entry.a), name(entry.b))
}

/// What a row says at its right end: whether the user is asked or stopped the two, else how far `m` has come. A failure
/// is in short; the conversation has its reason.
fn state(
    feed: &MessageFeed,
    m: &AgentMessageView,
    c: &ChromeColors,
) -> (&'static str, Option<Color32>) {
    let pair = feed.pair(m.from.id, m.to.id);
    if pair.is_some_and(|p| p.asking.is_some()) {
        return ("Asking you", Some(c.status_text.needs_you));
    }
    if pair.is_some_and(|p| p.stopped) {
        return ("Stopped", None);
    }
    match &m.state {
        DeliveryView::Failed(_) => ("Not delivered", Some(c.status_text.failed)),
        DeliveryView::NotSent => (state_words(&m.state).0, Some(c.status_text.needs_you)),
        DeliveryView::Waiting | DeliveryView::Notified | DeliveryView::Read => {
            (state_words(&m.state).0, None)
        }
    }
}

/// The start of `text` in one line, after `detail`.
fn start(detail: &str, text: &str) -> String {
    let mut line = String::new();
    if !detail.is_empty() {
        line.push_str(detail);
        line.push_str(" · ");
    }
    let mut words = text.split_whitespace();
    line.extend(words.next());
    let mut chars = 0;
    for word in words {
        chars += word.len();
        if chars > START {
            // More than any row has room for: the cut to it puts the mark.
            line.push_str(" …");
            break;
        }
        line.push(' ');
        line.push_str(word);
    }
    line
}

/// One conversation's row in `rect`; whether it was clicked.
fn row_ui(ui: &Ui, rect: Rect, entry: &Entry, is_chosen: bool, s: &Sources<'_>) -> bool {
    let Some(m) = s.feed.message(entry.last) else {
        return false;
    };
    let (ctx, c) = (ui.ctx(), s.colors);
    // Not in the order of the Tab key: the search box has the keyboard, and its Up and Down choose.
    let id = Id::unique(("witty-conversation", entry.a, entry.b));
    let resp = ui.interact(rect, id, Sense::CLICK);
    let (words, ink) = state(s.feed, m, c);
    resp.widget_info(|| {
        let label = format!("{}, {}, {words}", whole_names(s.feed, entry), &*m.text);
        WidgetInfo::selected(Role::ListItem, true, is_chosen, label)
    });
    let fill = match (is_chosen, resp.hovered()) {
        (true, _) => Some(c.selection),
        (false, true) => Some(c.hover),
        (false, false) => None,
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    }
    // `dim` is not readable on a fill.
    let dim = if fill.is_some() { c.text } else { c.dim };

    let title = TextStyle::Body.resolve(ui.style());
    let small = FontId::proportional(HEAD_SIZE);
    let at = local_time(UNIX_EPOCH + Duration::from_millis(m.at_unix_ms));
    let time = kept_text::keyed(ctx, ("conversation time", at, s.today), &small, || {
        at.map_or_else(String::new, |at| short_time_text(at, s.today))
    });
    let line = Line::of(rect, 0);
    let room = line.end(ui, time, dim);
    let (names, names_cut) = names(ui, s.feed, entry, &title, room);
    line.start(ui, names, c.strong);

    let line = Line::of(rect, 1);
    let room = line.end(ui, kept_text::text(ctx, words, &small), ink.unwrap_or(dim));
    let key = (
        "conversation start",
        s.feed.generation(),
        m.id,
        &entry.detail,
    );
    let glyph = |ch| char_width(ui, ch, &small);
    let text = kept_text::keyed_cut(ctx, key, &small, room, glyph, || {
        start(&entry.detail, &m.text)
    });
    line.start(ui, text.galley, dim);

    if names_cut || (text.cut && !entry.detail.is_empty()) {
        whole_tooltip(&resp, (entry.a, entry.b), || {
            let names = whole_names(s.feed, entry);
            Some(if entry.detail.is_empty() {
                names.into()
            } else {
                format!("{names}\n{}", entry.detail).into()
            })
        });
    }
    resp.clicked()
}

/// One of the two lines of a row.
struct Line {
    left: f32,
    right: f32,
    y: f32,
}

impl Line {
    fn of(row: Rect, line: u8) -> Self {
        Self {
            left: row.left() + PAD,
            right: row.right() - PAD,
            y: row.top() + if line == 0 { 18.0 } else { 37.0 },
        }
    }

    /// Paints `galley` at the right end; the room that leaves before it.
    fn end(&self, ui: &Ui, galley: Arc<Galley>, ink: Color32) -> f32 {
        let size = galley.size();
        let at = pos2(self.right - size.x, self.y - size.y / 2.0);
        ui.painter().galley(at, galley, ink);
        (at.x - GAP - self.left).max(0.0)
    }

    /// Paints `galley` at the left end.
    fn start(&self, ui: &Ui, galley: Arc<Galley>, ink: Color32) {
        let at = pos2(self.left, self.y - galley.size().y / 2.0);
        ui.painter().galley(at, galley, ink);
    }
}

/// The row of an agent that cannot take part, in `rect`: its name and why. Whether what to do about it is to be shown,
/// or hidden again.
fn blocked_ui(ui: &Ui, rect: Rect, agent: &Blocked, is_shown: bool, c: &ChromeColors) -> bool {
    let ctx = ui.ctx();
    let id = Id::unique(("witty-blocked-agent", agent.term));
    let small = FontId::proportional(HEAD_SIZE);
    let (why, can_restart) = match &agent.state {
        MessagesStateView::NotYet { why } => (why.as_str(), false),
        _ => ("Can't receive messages until it restarts.", true),
    };
    let row = ui.interact(rect, id, Sense::hover());
    row.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{}: {why}", agent.name)));

    let line = Line::of(rect, 0);
    let mut clicked = false;
    let mut room = line.right - line.left;
    if can_restart {
        let words = if is_shown { "Hide" } else { "Show how" };
        let label = kept_text::text(ctx, words, &small);
        let size = label.size();
        let at = Rect::from_center_size(pos2(line.right - size.x / 2.0, line.y), size);
        let how = ui.interact(at.expand2(vec2(4.0, 6.0)), id.with("how"), Sense::click());
        how.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("{words}: {}", agent.name))
        });
        let under = Stroke::new(1.0, c.link_text);
        ui.painter().hline(at.x_range(), at.bottom(), under);
        if how.has_focus() {
            let edge = Stroke::new(1.0, c.accent);
            let out = egui::StrokeKind::Outside;
            ui.painter().rect_stroke(how.rect, 3.0, edge, out);
        }
        room = line.end(ui, label, c.link_text);
        clicked = how.clicked();
    }
    let title = TextStyle::Body.resolve(ui.style());
    let glyph = |ch| char_width(ui, ch, &title);
    let name = kept_text::cut(ctx, &agent.name, &title, room, glyph);
    line.start(ui, name.galley, c.text);

    let line = Line::of(rect, 1);
    let glyph = |ch| char_width(ui, ch, &small);
    let text = kept_text::cut(ctx, why, &small, line.right - line.left, glyph);
    line.start(ui, text.galley, c.dim);
    if name.cut || text.cut {
        whole_tooltip(&row, agent.term, || {
            Some(format!("{}\n{why}", agent.name).into())
        });
    }
    clicked
}

/// How to start `agent` again, from the top of `rect`; its height.
fn how_ui(
    ui: &mut Ui,
    rect: Rect,
    agent: &Blocked,
    c: &ChromeColors,
    ask: &mut Option<Ask>,
) -> f32 {
    let MessagesStateView::NeedsRestart { command, other_tab } = &agent.state else {
        return 0.0;
    };
    let at = Rect::from_min_max(
        rect.min + vec2(PAD, 0.0),
        pos2(rect.right() - PAD, f32::INFINITY),
    );
    let builder = UiBuilder::new()
        .max_rect(at)
        .scope_id(Id::unique(("witty-restart-agent", agent.term)));
    let mut ui = ui.new_child(builder);
    restart_ui(&mut ui, command, *other_tab, c, ask);
    ui.min_rect().height()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rows_text_is_one_line() {
        assert_eq!(start("", "a\n\n  b\tc "), "a b c");
        assert_eq!(start("here", ""), "here · ");
        let long = "word ".repeat(500);
        let line = start("", &long);
        assert!(line.ends_with(" …") && line.len() < 400, "{}", line.len());
    }
}
