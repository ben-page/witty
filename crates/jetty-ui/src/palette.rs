//! The command palette: a filter-and-rank model over entries from
//! [`PaletteSource`]s, and the modal that shows it.

use egui::{Align2, FontId, Id, Key, Modal, Modifiers, Sense, TextEdit, Vec2};
use jetty_config::Chord;

use crate::chords::chord_label;
use crate::command::{Command, CommandId, Offer, WindowFacts, WorkspaceChoice};
use crate::menus::split_with_profile;
use crate::shortcuts::chord_matches;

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
            Self::SplitWithProfile(i) => split_with_profile(facts, i),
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
}

/// Contributes palette entries.
pub trait PaletteSource {
    /// Appends this source's entries.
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
                    keywords: spec.action.map_or_default(|a| a.name().replace('_', " ")),
                    shortcut: spec.action.and_then(|a| chord_label(facts.bindings, a)),
                    target: PaletteTarget::Builtin(spec.id),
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
        // Best of prev[k] + k over k <= j - 2: the non-adjacent origins,
        // each costing one point per skipped char (j - k - 1).
        let mut far = NONE;
        for j in 0..hay.len() {
            cur[j] = NONE;
            if j >= 2 {
                far = far.max(prev[j - 2].saturating_add(i32::try_from(j - 2).unwrap_or(0)));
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
    prev.into_iter().filter(|&s| s > NONE / 2).max()
}

/// How well `query` matches `haystack` (higher is better), or `None` when
/// some query char does not appear in order.
#[must_use]
pub fn score(query: &str, haystack: &str) -> Option<i32> {
    let hay: Vec<char> = haystack.chars().flat_map(char::to_lowercase).collect();
    score_chars(&normalize(query), &hay)
}

/// The palette's state: the entries, the query and the ranked matches.
pub struct Palette {
    query: String,
    entries: Vec<PaletteEntry>,
    /// Each entry's lowercased `label + " " + keywords`.
    haystacks: Vec<Vec<char>>,
    /// Indices into `entries`, best first.
    matches: Vec<usize>,
    selected: usize,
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
        let matches = (0..entries.len()).collect();
        Self {
            query: String::new(),
            entries,
            haystacks,
            matches,
            selected: 0,
            fresh: true,
        }
    }

    /// Re-ranks for a new query and selects the first match.
    pub fn set_query(&mut self, q: &str) {
        self.query.clear();
        self.query.push_str(q);
        self.selected = 0;
        let nq = normalize(q);
        if nq.is_empty() {
            // Everything matches with score 0: registration order.
            self.matches.clear();
            self.matches.extend(0..self.entries.len());
            return;
        }
        let mut scored: Vec<(i32, usize)> = self
            .haystacks
            .iter()
            .enumerate()
            .filter_map(|(i, h)| score_chars(&nq, h).map(|s| (s, i)))
            .collect();
        // Best score first; equal scores keep declaration order.
        scored.sort_by(|(sa, ia), (sb, ib)| sb.cmp(sa).then_with(|| ia.cmp(ib)));
        self.matches.clear();
        self.matches.extend(scored.into_iter().map(|(_, i)| i));
    }

    /// Moves the selection, staying within the matches.
    pub fn move_selection(&mut self, delta: isize) {
        let last = self.matches.len().saturating_sub(1);
        self.selected = self.selected.saturating_add_signed(delta).min(last);
    }

    /// The selected entry, if anything matches.
    #[must_use]
    pub fn chosen(&self) -> Option<&PaletteEntry> {
        self.matches.get(self.selected).map(|&i| &self.entries[i])
    }

    /// The rows to draw: at most [`MAX_ROWS`], keeping the selection in
    /// view. Each item is `(position among the matches, entry)`.
    pub fn visible(&self) -> impl Iterator<Item = (usize, &PaletteEntry)> {
        let start = (self.selected + 1).saturating_sub(MAX_ROWS);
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

/// Rows one page key moves.
const PAGE: isize = 12;
const WIDTH: f32 = 560.0;
const ROW_HEIGHT: f32 = 24.0;

/// The shortcut text's colour: weak on a plain row, strong on the
/// highlighted row (weak text on the selection fill has too little
/// contrast).
fn shortcut_color(visuals: &egui::Visuals, highlighted: bool) -> egui::Color32 {
    if highlighted {
        visuals.strong_text_color()
    } else {
        visuals.weak_text_color()
    }
}

/// Draws the palette as a modal and handles its keys and mouse.
pub fn show(ctx: &egui::Context, p: &mut Palette, toggle_chord: Option<&Chord>) -> PaletteOutcome {
    // Keys are taken before the text field sees them.
    // The toggle chord counts only as a fresh press (not a key-repeat while
    // held) after the palette's first frame.
    let fresh = std::mem::replace(&mut p.fresh, false);
    let mut close = false;
    let mut enter = false;
    ctx.input_mut(|i| {
        if let Some(chord) = toggle_chord.filter(|_| !fresh) {
            close |= i.events.iter().any(|e| {
                matches!(e, egui::Event::Key { key, physical_key, pressed: true, repeat: false, modifiers }
                    if chord_matches(chord, *key, *physical_key, *modifiers))
            });
        }
        close |= i.consume_key(Modifiers::NONE, Key::Escape);
        enter = i.consume_key(Modifiers::NONE, Key::Enter);
        for (key, delta) in [
            (Key::ArrowUp, -1),
            (Key::ArrowDown, 1),
            (Key::PageUp, -PAGE),
            (Key::PageDown, PAGE),
        ] {
            while i.consume_key(Modifiers::NONE, key) {
                p.move_selection(delta);
            }
        }
    });
    if close {
        return PaletteOutcome::Close;
    }
    if enter {
        return p.chosen().map_or(PaletteOutcome::Open, |e| {
            PaletteOutcome::Run(e.target.clone())
        });
    }

    let width = WIDTH.min(ctx.content_rect().width() * 0.9);
    let mut query = std::mem::take(&mut p.query);
    let mut changed = false;
    let mut hover = None;
    let mut click = None;
    let res = Modal::new(Id::unique("jetty-palette")).show(ctx, |ui| {
        ui.set_width(width);
        let edit = ui.add(
            TextEdit::singleline(&mut query)
                .desired_width(f32::INFINITY)
                .hint_text("Type a command"),
        );
        if !edit.has_focus() {
            edit.request_focus();
        }
        changed = edit.changed();
        ui.add_space(4.0);
        let moved = ui.input(|i| i.pointer.delta() != Vec2::ZERO);
        for (pos, entry) in p.visible() {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, ROW_HEIGHT), Sense::click());
            if pos == p.selected {
                ui.painter()
                    .rect_filled(rect, 3.0, ui.visuals().selection.bg_fill);
            }
            let font = FontId::proportional(14.0);
            ui.painter().text(
                rect.left_center() + Vec2::new(6.0, 0.0),
                Align2::LEFT_CENTER,
                &entry.label,
                font.clone(),
                ui.visuals().strong_text_color(),
            );
            if let Some(shortcut) = &entry.shortcut {
                ui.painter().text(
                    rect.right_center() - Vec2::new(6.0, 0.0),
                    Align2::RIGHT_CENTER,
                    shortcut,
                    font,
                    shortcut_color(ui.visuals(), pos == p.selected),
                );
            }
            if resp.hovered() && moved {
                hover = Some(pos);
            }
            if resp.clicked() {
                click = Some(pos);
            }
        }
    });
    if changed {
        p.set_query(&query);
    } else {
        p.query = query;
    }
    if let Some(pos) = hover {
        p.selected = pos;
    }
    if let Some(&i) = click.and_then(|pos| p.matches.get(pos)) {
        return PaletteOutcome::Run(p.entries[i].target.clone());
    }
    if res.backdrop_response.clicked() {
        return PaletteOutcome::Close;
    }
    PaletteOutcome::Open
}

#[cfg(test)]
mod tests;
