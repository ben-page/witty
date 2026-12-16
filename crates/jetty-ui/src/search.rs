//! The search bar's model (pure, tested): the query, the regex toggle, the
//! current match and the visible matches, and the requests they send.
//!
//! The server searches (`ClientMsg::Search`, one match at a time, and
//! `ClientMsg::SearchVisible`, every match in the viewport); the bar only
//! decides what to ask for and keeps the answers. Typing searches toward
//! older text from the viewport's last cell; Enter moves to the next older
//! match and Shift+Enter to the next newer one, from the current match. A
//! search that finds nothing wraps once from the edge of the text, on the
//! screen it started on (`SearchFrom::Edge`). Every key press (with its
//! text), `Text` and `Paste` event goes to the bar while it is open: none
//! reaches a terminal.
//!
//! `matches` holds the match model (where searches start, and the status the
//! bar shows); `visible` the bar's visible matches (the request for every
//! match in the viewport and its answer).

use egui::{Event, Key, Modifiers};
use jetty_config::{Action, Chord};
use jetty_protocol::{
    CaseMode, ClientMsg, Direction, MAX_SEARCH_PATTERN, PatternKind, PosRange, SearchFrom,
    SearchOutcome, SearchQuery, TerminalId, WireText,
};

use crate::key_units::KeyUnit;
use crate::line_field::LineField;

mod matches;
pub use matches::{SearchEdges, SearchStatus};
mod visible;
use visible::{VisibleInFlight, VisibleKey};

/// What the search bar and the Overview say when their search text was cut. It names [`MAX_SEARCH_PATTERN`], the most
/// either holds.
pub(crate) const SEARCH_CUT_NOTICE: &str =
    "Search text cut at 4,096 bytes; the rest is not searched.";
const _: () = assert!(MAX_SEARCH_PATTERN == 4096);

/// What a key, `Text` or `Paste` event did in the bar.
#[derive(Clone, Debug, PartialEq)]
pub enum BarKey {
    /// The bar took it; nothing to send.
    Consumed,
    /// Send this search to the server.
    Send(ClientMsg),
    /// Ask for the clipboard: its text arrives as a `Paste` event and goes
    /// into the query.
    Paste,
    /// Close the bar.
    Close,
    /// Copy the window's selection (the copy chord); the bar stays open.
    Copy,
}

/// What the bar needs to read a key: the shortcuts (to know the paste
/// chord) and where searches start.
pub struct BarInput<'a> {
    /// The configured shortcuts.
    pub bindings: &'a [(Chord, Action)],
    /// Where searches start.
    pub edges: SearchEdges,
}

/// The search last sent, waiting for its answer. One from an `Edge` is the
/// once-only wrap.
#[derive(Clone, Copy, Debug)]
struct PendingSearch {
    id: u32,
    direction: Direction,
    from: SearchFrom,
}

/// The search bar of one terminal.
#[derive(Debug)]
pub struct SearchBar {
    /// The terminal searched.
    pub term: TerminalId,
    /// The pattern typed so far (at most `MAX_SEARCH_PATTERN` bytes).
    field: LineField,
    /// The pattern is a regular expression (Alt+R).
    pub regex: bool,
    /// What the last search found.
    pub status: SearchStatus,
    /// The match the bar moved to. Private: the bar's methods keep
    /// `status` in step with it.
    current: Option<PosRange>,
    /// Every match starting in the viewport, as last answered (reused: cleared,
    /// never dropped).
    pub visible: Vec<PosRange>,
    next_id: u32,
    search: Option<PendingSearch>,
    /// What the last visible-matches request covered; `None` once rows
    /// changed under it.
    visible_sent: Option<VisibleKey>,
    visible_in_flight: Option<VisibleInFlight>,
    /// Bumped whenever the query or the regex flag changes.
    generation: u32,
}

/// The request ids, which outlive each bar: a reopened bar never takes an
/// answer meant for the one before. The open bar itself is the window's
/// keyboard mode ([`crate::key_mode::KeyMode::Search`]).
#[derive(Debug, Default)]
pub struct SearchSlot {
    /// The last request id a closed bar used.
    last_id: u32,
}

impl SearchSlot {
    /// A new bar on `term`, its request ids following the last bar's.
    #[must_use]
    pub fn open(&self, term: TerminalId) -> SearchBar {
        let mut bar = SearchBar::new(term);
        bar.next_id = self.last_id;
        bar
    }

    /// `bar` closed: the next bar's request ids follow its.
    pub fn close(&mut self, bar: &SearchBar) {
        self.last_id = bar.next_id;
    }
}

impl SearchBar {
    /// An empty bar for `term`.
    #[must_use]
    pub fn new(term: TerminalId) -> Self {
        Self {
            term,
            field: LineField::new(MAX_SEARCH_PATTERN),
            regex: false,
            status: SearchStatus::Idle,
            current: None,
            visible: Vec::new(),
            next_id: 0,
            search: None,
            visible_sent: None,
            visible_in_flight: None,
            generation: 0,
        }
    }

    /// The pattern typed so far.
    #[must_use]
    pub fn query(&self) -> &str {
        self.field.text()
    }

    /// Whether the pattern is less than was entered: text was dropped at the cap, and nothing was deleted since.
    pub(crate) fn was_cut(&self) -> bool {
        self.field.was_cut()
    }

    /// Reads one unit of input (a key press with its text). Text, a key's
    /// text and pasted text append to the query and search toward older
    /// text from the viewport's last cell; Backspace deletes; Enter searches
    /// toward older text from the current match, Shift+Enter toward newer;
    /// Alt+R toggles regex and searches again; the paste chord asks for the
    /// clipboard; the copy chord copies the window's selection; Esc or the
    /// find chord closes. A key the bar uses, or a chord, types nothing.
    /// Every other unit is consumed. Text that would take the query past
    /// `MAX_SEARCH_PATTERN` bytes is not added ([`Self::was_cut`]).
    pub(crate) fn key(&mut self, unit: &KeyUnit<'_>, input: &BarInput<'_>) -> BarKey {
        match unit.event {
            Event::Text(_) | Event::Paste(_) => self.edit(unit, &input.edges),
            Event::Key {
                key,
                physical_key,
                pressed: true,
                modifiers,
                ..
            } => self.press(unit, *key, *physical_key, *modifiers, input),
            _ => BarKey::Consumed,
        }
    }

    /// A key press and its text: the bar's own keys, the paste, copy or find
    /// chord, or typing.
    fn press(
        &mut self,
        unit: &KeyUnit<'_>,
        key: Key,
        physical: Option<Key>,
        mods: Modifiers,
        input: &BarInput<'_>,
    ) -> BarKey {
        if is_paste(key, physical, mods, input.bindings) {
            return BarKey::Paste;
        }
        match crate::shortcuts::match_action(input.bindings, key, physical, mods) {
            Some(Action::Copy) => return BarKey::Copy,
            Some(Action::Find) => return BarKey::Close,
            _ => {}
        }
        let chord = mods.ctrl || mods.alt || mods.mac_cmd;
        match key {
            Key::Escape if !chord => BarKey::Close,
            Key::Enter if !chord => {
                let direction = if mods.shift {
                    Direction::Forward
                } else {
                    Direction::Backward
                };
                self.step(direction, &input.edges)
            }
            Key::R if mods.alt && !mods.ctrl && !mods.shift => {
                self.regex = !self.regex;
                self.query_changed(&input.edges)
            }
            // Backspace and typing: the field's. A chord types nothing, even where the platform sends text.
            _ => self.edit(unit, &input.edges),
        }
    }

    /// An input method's commit: typed into the query, which searches again
    /// as typing does.
    pub(crate) fn commit(&mut self, text: &str, edges: &SearchEdges) -> BarKey {
        if self.field.insert(text) {
            self.query_changed(edges)
        } else {
            BarKey::Consumed
        }
    }

    /// The field reads `unit`; a changed query searches again.
    fn edit(&mut self, unit: &KeyUnit<'_>, edges: &SearchEdges) -> BarKey {
        if self.field.key(unit) {
            self.query_changed(edges)
        } else {
            BarKey::Consumed
        }
    }

    /// The query or the regex flag changed: earlier matches no longer
    /// apply, and a non-empty query searches from the viewport's last cell.
    fn query_changed(&mut self, edges: &SearchEdges) -> BarKey {
        self.generation = self.generation.wrapping_add(1);
        self.current = None;
        self.visible.clear();
        if self.query().is_empty() {
            self.search = None;
            self.status = SearchStatus::Idle;
            return BarKey::Consumed;
        }
        let Some(pattern) = self.pattern() else {
            // Over the wire's cap (typing keeps it within; only a query set from outside can be): refused, as a
            // pattern the server could not read.
            self.search = None;
            self.status = SearchStatus::BadQuery;
            return BarKey::Consumed;
        };
        BarKey::Send(self.send_search(pattern, Direction::Backward, SearchFrom::At(edges.start)))
    }

    /// The query as the wire carries it; `None` over `MAX_SEARCH_PATTERN` bytes (refused, never cut).
    fn pattern(&self) -> Option<WireText<MAX_SEARCH_PATTERN>> {
        WireText::try_new(self.query()).ok()
    }

    /// Enter or Shift+Enter: the next match from the current one (from the
    /// viewport's last cell when there is none).
    fn step(&mut self, direction: Direction, edges: &SearchEdges) -> BarKey {
        if self.query().is_empty() || self.status == SearchStatus::BadQuery {
            return BarKey::Consumed;
        }
        let Some(pattern) = self.pattern() else {
            return BarKey::Consumed;
        };
        let from = self.current.map_or(edges.start, |c| c.start);
        BarKey::Send(self.send_search(pattern, direction, SearchFrom::At(from)))
    }

    /// The search for `pattern` (the query) from `from`, remembered as the one whose
    /// answer is wanted.
    fn send_search(
        &mut self,
        pattern: WireText<MAX_SEARCH_PATTERN>,
        direction: Direction,
        from: SearchFrom,
    ) -> ClientMsg {
        let id = self.next_request();
        self.search = Some(PendingSearch {
            id,
            direction,
            from,
        });
        self.status = SearchStatus::Searching;
        ClientMsg::Search {
            term: self.term,
            request: id,
            query: self.query_from(pattern, from, direction),
        }
    }

    /// The query as the server takes it: smart case, literal or regex.
    fn query_from(
        &self,
        pattern: WireText<MAX_SEARCH_PATTERN>,
        from: SearchFrom,
        direction: Direction,
    ) -> SearchQuery {
        SearchQuery {
            pattern,
            kind: if self.regex {
                PatternKind::Regex
            } else {
                PatternKind::Literal
            },
            case: CaseMode::Smart,
            from,
            direction,
        }
    }

    fn next_request(&mut self) -> u32 {
        self.next_id = self.next_id.wrapping_add(1);
        self.next_id
    }

    /// Takes the answer to a search: a found match becomes current and is
    /// revealed (`ScrollTo`). Nothing found, or a start that is gone, wraps
    /// once: a search `At` a position searches again from the edge of the
    /// text on that position's screen (the search returned). A search from
    /// the edge that finds nothing, or answers `Gone` (the screen switched
    /// since), says "No matches" and never searches the other screen.
    /// Answers to any but the latest search are ignored.
    pub fn on_result(&mut self, id: u32, outcome: SearchOutcome) -> Option<ClientMsg> {
        let p = self.search.filter(|p| p.id == id)?;
        self.search = None;
        match outcome {
            SearchOutcome::Found(range) => {
                self.current = Some(range);
                self.status = SearchStatus::Found {
                    wrapped: matches!(p.from, SearchFrom::Edge(_)),
                };
                Some(ClientMsg::ScrollTo {
                    term: self.term,
                    at: range.start,
                })
            }
            SearchOutcome::BadPattern(_) => {
                self.current = None;
                self.visible.clear();
                self.status = SearchStatus::BadQuery;
                None
            }
            outcome @ (SearchOutcome::NotFound | SearchOutcome::Gone) => {
                if outcome == SearchOutcome::Gone {
                    self.current = None;
                }
                if let SearchFrom::At(at) = p.from
                    && let Some(pattern) = self.pattern()
                {
                    let edge = SearchFrom::Edge(at.screen);
                    return Some(self.send_search(pattern, p.direction, edge));
                }
                self.current = None;
                self.status = SearchStatus::NotFound;
                None
            }
        }
    }

    /// The match the bar moved to.
    #[must_use]
    pub fn current(&self) -> Option<PosRange> {
        self.current
    }

    /// Drops the current match (its text was rewritten, evicted or left the
    /// screen), and with it a status that names one ("Found", "Wrapped").
    pub fn clear_current(&mut self) {
        self.current = None;
        if matches!(self.status, SearchStatus::Found { .. }) {
            self.status = SearchStatus::Idle;
        }
    }
}

/// Whether a key press is a paste chord, Paste Raw's too (or Shift+Insert, which pastes
/// too).
fn is_paste(
    key: Key,
    physical: Option<Key>,
    mods: Modifiers,
    bindings: &[(Chord, Action)],
) -> bool {
    matches!(
        crate::shortcuts::match_action(bindings, key, physical, mods),
        Some(Action::Paste | Action::PasteRaw)
    ) || (key == Key::Insert && mods.shift && !mods.ctrl && !mods.alt)
}

#[cfg(test)]
mod tests;
