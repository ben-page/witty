//! The command palette: a filter-and-rank model over entries from
//! [`PaletteSource`]s, and the modal that shows it.
//!
//! The module `view` draws the modal and takes its keys and mouse. The module
//! `score_tests` tests the score alone; `tests` the rows and their ranking;
//! `frame_tests` the palette's frames, chord and enabled rows; `view_tests`
//! what it draws and how its rows take clicks and page keys.
//! `conformance` runs the same source contract against every implementation.

use crate::chords::chord_label;
use crate::command::{Command, CommandId, Offer, WindowFacts, WorkspaceChoice};
use crate::uncut::Uncut;

/// Rows shown at once.
pub const MAX_ROWS: usize = 12;

/// What choosing an entry does.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum PaletteTarget {
    /// Run a built-in command: its spec resolves it when the row is picked,
    /// against the window as it is then.
    Builtin(CommandId),
    /// Run a menu command.
    Command(Command),
    /// A row whose target (a pane or a tab) is found when the row is picked.
    Deferred(PaletteRow),
}

/// A palette row that stores what it means, not the pane or tab it acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaletteRow {
    /// Split the focused pane (right) with the profile at this index.
    SplitWithProfile(usize),
    /// Move the active tab to this workspace.
    MoveTab(WorkspaceChoice),
    /// Move the focused pane to this workspace.
    MovePane(WorkspaceChoice),
}

impl PaletteRow {
    /// The command this row runs in the window as it is now: `None` when
    /// its pane or tab is gone, or cannot move (as the menus disable it).
    #[must_use]
    pub fn resolve(&self, facts: &WindowFacts<'_>) -> Option<Command> {
        match *self {
            Self::SplitWithProfile(i) => facts.split_with_profile(i),
            Self::MoveTab(to) => facts
                .movable_tab()
                .map(|tab| Command::MoveTabToWorkspace(tab, to)),
            Self::MovePane(to) => facts
                .movable_pane()
                .map(|pane| Command::MovePaneToWorkspace(pane, to)),
        }
    }
}

impl PaletteTarget {
    /// The command this row runs in the window as it is now, or `None`
    /// when it resolves to nothing (such a row runs nothing).
    #[must_use]
    pub fn resolve(&self, facts: &WindowFacts<'_>) -> Option<Command> {
        match self {
            Self::Builtin(id) => (id.spec().resolve)(facts),
            Self::Command(c) => Some(*c),
            Self::Deferred(row) => row.resolve(facts),
        }
    }
}

/// One row of the palette.
#[derive(Clone, Debug)]
pub struct PaletteEntry {
    /// The text shown.
    pub label: String,
    /// Extra words the query can match.
    pub keywords: String,
    /// The shortcut shown on the right.
    pub shortcut: Option<String>,
    /// What choosing the row does.
    pub target: PaletteTarget,
    /// What the label names, when it shows that name cut: hovering the row
    /// shows it whole.
    pub uncut: Option<Uncut>,
}

/// Contributes palette entries.
pub trait PaletteSource {
    /// Appends this source's rows in display order, leaving earlier rows untouched.
    /// Called on the window thread when the palette opens. Use the supplied facts
    /// without blocking. A source can contribute no rows.
    fn entries(&self, facts: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>);
}

/// One row per built-in command the window offers ([`CommandId::offer`]),
/// in table order, with its name and its bound shortcut. A window with a
/// workspace lists every one, whether or not it can act now; a window with
/// none lists only what can run there (#130).
pub struct BuiltinSource;

impl PaletteSource for BuiltinSource {
    fn entries(&self, facts: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
        out.extend(
            CommandId::ALL
                .iter()
                .filter_map(|id| id.offer(facts))
                .filter(|offer| facts.has_workspace || offer.command.is_some())
                .map(|Offer { spec, .. }| PaletteEntry {
                    label: spec.name.to_owned(),
                    keywords: spec.action.name().replace('_', " "),
                    shortcut: chord_label(facts.bindings, spec.action),
                    target: PaletteTarget::Builtin(spec.id),
                    uncut: None,
                }),
        );
    }
}

/// The query as matched: lowercase, `_` as a space, spaces removed.
fn normalize(q: &str) -> Vec<char> {
    q.chars()
        .map(|c| if c == '_' { ' ' } else { c })
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

const WORD_START: i32 = 16;
const FIRST_CHAR: i32 = 8;
const ADJACENT: i32 = 8;
const SCATTERED: i32 = 1;
/// "No alignment": far below any real score, far from overflow.
const NONE: i32 = i32::MIN / 2;

/// Best alignment of `q` (normalized) in `hay` (lowercased), or `None`.
fn score_chars(q: &[char], hay: &[char]) -> Option<i32> {
    if q.is_empty() {
        return Some(0);
    }
    if q.len() > hay.len() {
        return None;
    }
    let gain = |j: usize, adjacent: bool| {
        if j == 0 {
            WORD_START + FIRST_CHAR
        } else if !hay[j - 1].is_alphanumeric() {
            WORD_START
        } else if adjacent {
            ADJACENT
        } else {
            SCATTERED
        }
    };
    // prev[j]: best score with the previous query char matched at hay[j].
    let mut prev = vec![NONE; hay.len()];
    let mut cur = vec![NONE; hay.len()];
    for (j, &h) in hay.iter().enumerate() {
        if h == q[0] {
            prev[j] = gain(j, false);
        }
    }
    for &qc in &q[1..] {
        // Best of prev[k] + k over the reachable k <= j - 2 (prev[k] > NONE):
        // the non-adjacent origins, each costing one point per skipped char
        // (j - k - 1). An unreachable origin never feeds `far`, so every
        // cur[j] is NONE or a real score.
        let mut far = NONE;
        for j in 0..hay.len() {
            cur[j] = NONE;
            if j >= 2 && prev[j - 2] > NONE {
                far = far.max(prev[j - 2] + i32::try_from(j - 2).unwrap_or(0));
            }
            if hay[j] != qc {
                continue;
            }
            let mut best = NONE;
            if j >= 1 && prev[j - 1] > NONE {
                best = prev[j - 1] + gain(j, true);
            }
            if far > NONE {
                let skipped = i32::try_from(j).unwrap_or(0) - 1;
                best = best.max(far - skipped + gain(j, false));
            }
            cur[j] = best;
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev.into_iter().filter(|&s| s > NONE).max()
}

/// How well `query` matches `haystack` (higher is better), or `None` when
/// some query char does not appear in order.
#[cfg(test)]
#[must_use]
pub fn score(query: &str, haystack: &str) -> Option<i32> {
    let hay: Vec<char> = haystack.chars().flat_map(char::to_lowercase).collect();
    score_chars(&normalize(query), &hay)
}

/// The palette's state: the entries, the query and the ranked matches.
/// `Default` is an empty placeholder for taking the palette out of its slot.
#[derive(Default)]
pub struct Palette {
    query: String,
    entries: Vec<PaletteEntry>,
    /// Each entry's lowercased `label + " " + keywords`.
    haystacks: Vec<Vec<char>>,
    /// Indices into `entries`, best first.
    matches: Vec<usize>,
    /// The position among the matches of the selected row: an enabled one,
    /// or `None` when no matching row can run.
    selected: Option<usize>,
    /// Not yet shown: the frame that opened the palette may still hold the
    /// toggle chord's press, which must not close it again.
    fresh: bool,
}

impl Palette {
    /// A palette listing `entries`, every one matching the empty query.
    #[must_use]
    pub fn new(entries: Vec<PaletteEntry>) -> Self {
        let haystacks = entries
            .iter()
            .map(|e| {
                let mut h = String::with_capacity(e.label.len() + 1 + e.keywords.len());
                h.push_str(&e.label);
                h.push(' ');
                h.push_str(&e.keywords);
                h.chars().flat_map(char::to_lowercase).collect()
            })
            .collect();
        let matches: Vec<usize> = (0..entries.len()).collect();
        // The first frame moves it off a row that cannot run ([`Self::settle`]).
        let selected = (!matches.is_empty()).then_some(0);
        Self {
            query: String::new(),
            entries,
            haystacks,
            matches,
            selected,
            fresh: true,
        }
    }

    /// Re-ranks for a new query and selects the first matching row that
    /// `is_enabled` accepts.
    pub fn set_query(&mut self, q: &str, is_enabled: impl Fn(&PaletteEntry) -> bool) {
        self.query.clear();
        self.query.push_str(q);
        self.selected = None;
        let nq = normalize(q);
        self.matches.clear();
        if nq.is_empty() {
            // Everything matches with score 0: registration order.
            self.matches.extend(0..self.entries.len());
        } else {
            let mut scored: Vec<(i32, usize)> = self
                .haystacks
                .iter()
                .enumerate()
                .filter_map(|(i, h)| score_chars(&nq, h).map(|s| (s, i)))
                .collect();
            // Best score first; equal scores keep declaration order.
            scored.sort_by(|(sa, ia), (sb, ib)| sb.cmp(sa).then_with(|| ia.cmp(ib)));
            self.matches.extend(scored.into_iter().map(|(_, i)| i));
        }
        self.settle(is_enabled);
    }

    /// Whether the row at `pos` among the matches is enabled.
    fn enabled_at(&self, pos: usize, is_enabled: &impl Fn(&PaletteEntry) -> bool) -> bool {
        self.matches
            .get(pos)
            .is_some_and(|&i| is_enabled(&self.entries[i]))
    }

    /// Keeps the selection on an enabled row: a selected row that is
    /// enabled stays; else the nearest enabled one after it, else before it;
    /// with none, nothing is selected. A row's state can change while the
    /// palette is open.
    pub fn settle(&mut self, is_enabled: impl Fn(&PaletteEntry) -> bool) {
        if self
            .selected
            .is_some_and(|s| self.enabled_at(s, &is_enabled))
        {
            return;
        }
        let from = self.selected.unwrap_or(0).min(self.matches.len());
        self.selected = (from..self.matches.len())
            .chain((0..from).rev())
            .find(|&pos| self.enabled_at(pos, &is_enabled));
    }

    /// Moves the selection `delta` rows, skipping rows that are not
    /// enabled and staying within the matches. At the end of the enabled
    /// rows it stays where it is.
    pub fn move_selection(&mut self, delta: isize, is_enabled: impl Fn(&PaletteEntry) -> bool) {
        let Some(current) = self.selected else {
            return;
        };
        let last = self.matches.len().saturating_sub(1);
        let target = current.saturating_add_signed(delta).min(last);
        let ok = |pos: &usize| self.enabled_at(*pos, &is_enabled);
        // Past the target, else back toward where it started: a page key
        // over a run of disabled rows still reaches the enabled rows short of it.
        let found = if delta > 0 {
            (target..=last)
                .find(ok)
                .or_else(|| (current + 1..target).rev().find(ok))
        } else {
            (0..=target)
                .rev()
                .find(ok)
                .or_else(|| (target + 1..current).find(ok))
        };
        if found.is_some() {
            self.selected = found;
        }
    }

    /// The selected entry, if anything matches.
    #[must_use]
    pub fn chosen(&self) -> Option<&PaletteEntry> {
        self.selected
            .and_then(|s| self.matches.get(s))
            .map(|&i| &self.entries[i])
    }

    /// The rows to draw: at most [`MAX_ROWS`], keeping the selection in
    /// view. Each item is `(position among the matches, entry)`.
    pub fn visible(&self) -> impl Iterator<Item = (usize, &PaletteEntry)> {
        let start = self
            .selected
            .map_or(0, |s| (s + 1).saturating_sub(MAX_ROWS));
        self.matches
            .iter()
            .enumerate()
            .skip(start)
            .take(MAX_ROWS)
            .map(|(pos, &i)| (pos, &self.entries[i]))
    }
}

/// What the palette wants after a frame.
#[derive(Debug, PartialEq)]
pub enum PaletteOutcome {
    /// Keep it open.
    Open,
    /// Close it.
    Close,
    /// Close it, then do this.
    Run(PaletteTarget),
}

mod view;
pub(crate) use view::modal_id;
pub use view::show;

#[cfg(test)]
mod conformance;
#[cfg(test)]
mod frame_tests;
#[cfg(test)]
mod score_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod view_tests;
