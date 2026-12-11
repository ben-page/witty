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
mod tests {
    use super::*;
    use crate::test_frame::HeadlessUi;
    use jetty_config::{Action, default_bindings};

    fn actions() -> Palette {
        actions_in(jetty_config::WindowMode::Window)
    }

    /// The built-in rows for a window in `mode` showing a workspace.
    fn actions_in(mode: jetty_config::WindowMode) -> Palette {
        let b = default_bindings();
        let mut out = Vec::new();
        BuiltinSource.entries(
            &WindowFacts {
                bindings: &b,
                window_mode: mode,
                has_workspace: true,
                ..WindowFacts::empty()
            },
            &mut out,
        );
        Palette::new(out)
    }

    #[test]
    fn a_window_with_no_workspace_lists_only_what_can_run() {
        use jetty_protocol::{TabView, TerminalId, WorkspaceId};
        let b = default_bindings();
        let tabs = [TabView::default(), TabView::default()];
        // Even with stale targets: nothing here may act on a workspace.
        let facts = WindowFacts {
            bindings: &b,
            window_mode: jetty_config::WindowMode::Window,
            has_workspace: false,
            focused: Some(TerminalId::from(1)),
            key_target: Some(TerminalId::from(1)),
            active_tab: Some(0),
            tabs: &tabs,
            has_selection: true,
            has_scratch: true,
            workspace: Some(WorkspaceId::from(1)),
            ..WindowFacts::empty()
        };
        let mut out = Vec::new();
        BuiltinSource.entries(&facts, &mut out);
        let labels: Vec<&str> = out.iter().map(|e| e.label.as_str()).collect();
        for gone in [
            "Split Right",
            "Close Pane",
            "Go to Tab 1",
            "Toggle Scratch Terminal",
        ] {
            assert!(!labels.contains(&gone), "{gone} is listed: {labels:?}");
        }
        assert_eq!(
            labels,
            [
                "New Tab",
                "New Window",
                "Font Bigger",
                "Font Smaller",
                "Font Reset",
                "Command Palette",
                "Open Settings",
                "Close Window",
                "Quit and End Everything",
                "Menu Mode",
                "New Workspace…",
                "Open Overview",
                "Keyboard Shortcuts",
                "User Guides",
                "About Jetty",
                "Save Font Size as Default",
                "Tab Style: Wrap",
                "Tab Style: Scroll",
                "Tab Position: Top",
                "Tab Position: Bottom",
            ]
        );
    }

    fn first(p: &mut Palette, q: &str) -> PaletteTarget {
        p.set_query(q);
        p.chosen()
            .unwrap_or_else(|| panic!("{q:?} matched nothing"))
            .target
            .clone()
    }

    #[test]
    fn builtin_rows_list_every_command_with_its_shortcut() {
        // With a workspace: every command, in table order, named as the
        // table names it, whether or not it can act now.
        let p = actions();
        let rows: Vec<(&str, &PaletteTarget)> = p
            .entries
            .iter()
            .map(|e| (e.label.as_str(), &e.target))
            .collect();
        let table: Vec<(&str, PaletteTarget)> = CommandId::ALL
            .iter()
            .map(|&id| (id.spec().name, PaletteTarget::Builtin(id)))
            .collect();
        assert_eq!(rows, table.iter().map(|(n, t)| (*n, t)).collect::<Vec<_>>());
        // A command with no action has no shortcut.
        for e in &p.entries {
            if let PaletteTarget::Builtin(id) = e.target
                && id.spec().action.is_none()
            {
                assert_eq!(e.shortcut, None, "{id:?}");
            }
        }
        let find = |a| {
            p.entries
                .iter()
                .find(|e| e.target == PaletteTarget::Builtin(a))
                .unwrap()
        };
        assert_eq!(
            find(CommandId::NewTab).shortcut.as_deref(),
            Some("Ctrl+Shift+T")
        );
        assert_eq!(
            find(CommandId::ToggleScratch).shortcut.as_deref(),
            Some("F12")
        );
        assert_eq!(
            find(CommandId::NewWindow).shortcut.as_deref(),
            Some("Ctrl+Shift+N")
        );
        assert_eq!(find(CommandId::MoveTabToNewWindow).shortcut, None);
    }

    #[test]
    fn single_mode_palette_hides_new_window_entries() {
        use jetty_config::WindowMode;
        let hidden = [CommandId::NewWindow, CommandId::MoveTabToNewWindow];
        let has = |p: &Palette, a: CommandId| {
            p.entries
                .iter()
                .any(|e| e.target == PaletteTarget::Builtin(a))
        };
        let single = actions_in(WindowMode::Single);
        for a in hidden {
            assert!(!has(&single, a), "{a:?} is listed");
        }
        assert_eq!(single.entries.len(), CommandId::ALL.len() - hidden.len());
        assert!(has(&single, CommandId::NewWorkspace));
        for mode in [WindowMode::Window, WindowMode::Switcher] {
            let p = actions_in(mode);
            for a in hidden {
                assert!(has(&p, a), "{a:?} is missing in {mode:?}");
            }
        }
    }

    #[test]
    fn palette_lists_toggle_activity_panel_with_its_chord() {
        let mut p = actions();
        let e = p
            .entries
            .iter()
            .find(|e| e.target == PaletteTarget::Builtin(CommandId::ToggleActivityPanel))
            .expect("listed");
        assert_eq!(e.label, "Toggle Activity Panel");
        assert_eq!(e.shortcut.as_deref(), Some("Ctrl+Shift+Y"));
        assert_eq!(
            first(&mut p, "activity"),
            PaletteTarget::Builtin(CommandId::ToggleActivityPanel)
        );
    }

    #[test]
    fn empty_query_lists_everything_in_order() {
        let mut p = actions();
        p.set_query("sr");
        p.set_query("");
        assert_eq!(p.matches, (0..CommandId::ALL.len()).collect::<Vec<_>>());
        assert_eq!(
            p.chosen().map(|e| e.target.clone()),
            Some(PaletteTarget::Builtin(CommandId::ALL[0]))
        );
    }

    #[test]
    fn word_starts_beat_scattered_letters() {
        let mut p = actions();
        p.set_query("sr");
        let order: Vec<_> = p.visible().map(|(_, e)| e.target.clone()).collect();
        let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
        assert!(at(CommandId::SplitRight).unwrap() < at(CommandId::ScrollPageUp).unwrap());
    }

    #[test]
    fn prefix_beats_inner_match() {
        let mut p = actions();
        p.set_query("pa");
        let order: Vec<_> = p
            .matches
            .iter()
            .map(|&i| p.entries[i].target.clone())
            .collect();
        let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
        assert!(at(CommandId::Paste).unwrap() < at(CommandId::CommandPalette).unwrap());
    }

    #[test]
    fn keywords_match_config_names() {
        let mut p = actions();
        assert_eq!(
            first(&mut p, "split_right"),
            PaletteTarget::Builtin(CommandId::SplitRight)
        );
        assert_eq!(
            first(&mut p, "toggle_scratch"),
            PaletteTarget::Builtin(CommandId::ToggleScratch)
        );
    }

    #[test]
    fn palette_ties_keep_declaration_order() {
        let mut p = actions();
        let toggle = "Toggle Scratch Terminal scratch";
        let promote = "Promote Scratch to Tab scratch";
        // Both say "scratch" at a word start: the same score.
        assert_eq!(score("scratch", toggle), score("scratch", promote));
        p.set_query("scratch");
        let order: Vec<_> = p
            .matches
            .iter()
            .map(|&i| p.entries[i].target.clone())
            .collect();
        let at = |a| order.iter().position(|t| *t == PaletteTarget::Builtin(a));
        assert!(
            at(CommandId::ToggleScratch).unwrap() < at(CommandId::PromoteScratch).unwrap(),
            "declaration order, not the shorter label: {order:?}"
        );
        assert_eq!(
            first(&mut p, "scratch"),
            PaletteTarget::Builtin(CommandId::ToggleScratch)
        );
    }

    #[test]
    fn exact_scores_follow_the_rules() {
        // "s" at index 0: a word start and the first char, 16 + 8 = 24.
        // "r" at index 6, after a space: a word start, 16. Skipped between
        // them: "plit " (indices 1 to 5), 5 chars at 1 point each, -5.
        // 24 - 5 + 16 = 35.
        assert_eq!(score("sr", "split right"), Some(35));
        assert_eq!(
            WORD_START + FIRST_CHAR - 5 * SCATTERED + WORD_START,
            35,
            "the arithmetic above, from the constants"
        );
    }

    #[test]
    fn highlighted_row_shortcut_uses_strong_text() {
        let v = egui::Visuals::dark();
        assert_eq!(shortcut_color(&v, true), v.strong_text_color());
        assert_eq!(shortcut_color(&v, false), v.weak_text_color());
        assert_ne!(v.strong_text_color(), v.weak_text_color());
    }

    #[test]
    fn query_is_case_insensitive() {
        let mut p = actions();
        assert_eq!(
            first(&mut p, "NEW TAB"),
            PaletteTarget::Builtin(CommandId::NewTab)
        );
        assert_eq!(
            first(&mut p, "new tab"),
            PaletteTarget::Builtin(CommandId::NewTab)
        );
        assert_eq!(score("SR", "Split Right"), score("sr", "split right"));
    }

    #[test]
    fn no_match_chooses_nothing() {
        let mut p = actions();
        p.set_query("xyzzy");
        assert_eq!(p.matches.len(), 0);
        assert!(p.chosen().is_none());
        assert_eq!(p.visible().count(), 0);
    }

    #[test]
    fn selection_moves_clamps_and_resets_on_new_query() {
        let mut p = actions();
        p.move_selection(-1);
        assert_eq!(p.selected, 0);
        p.move_selection(2);
        assert_eq!(p.selected, 2);
        p.move_selection(1000);
        assert_eq!(p.selected, CommandId::ALL.len() - 1);
        p.set_query("tab");
        assert_eq!(p.selected, 0);
        p.move_selection(-1000);
        assert_eq!(p.selected, 0);
    }

    #[test]
    fn visible_shows_at_most_twelve_rows_around_the_selection() {
        let mut p = actions();
        assert_eq!(p.visible().count(), MAX_ROWS);
        p.move_selection(20);
        let rows: Vec<_> = p.visible().map(|(i, _)| i).collect();
        assert_eq!(rows.len(), MAX_ROWS);
        assert!(rows.contains(&20));
    }

    #[test]
    fn odd_queries_do_not_panic() {
        let mut p = actions();
        for q in ["é", "日本", "   ", &"a".repeat(10_000), "\u{0}"] {
            p.set_query(q);
            let _ = p.chosen();
            let _ = p.visible().count();
        }
        p.set_query("   ");
        assert_eq!(p.matches.len(), CommandId::ALL.len());
        assert_eq!(score(&"a".repeat(10_000), "new tab"), None);
    }

    struct Profiles;
    impl PaletteSource for Profiles {
        fn entries(&self, _: &WindowFacts<'_>, out: &mut Vec<PaletteEntry>) {
            out.push(PaletteEntry {
                label: "Profile: fish".to_owned(),
                keywords: "shell".to_owned(),
                shortcut: None,
                target: PaletteTarget::Command(Command::NewTab),
            });
        }
    }

    /// The default Command Palette chord, Ctrl+Shift+P.
    fn palette_chord() -> Chord {
        default_bindings()
            .into_iter()
            .find(|(_, a)| *a == Action::CommandPalette)
            .map(|(c, _)| c)
            .unwrap()
    }

    fn key_p(pressed: bool) -> egui::Event {
        egui::Event::Key {
            key: Key::P,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::CTRL | Modifiers::SHIFT,
        }
    }

    /// Runs one egui frame with `events`, showing the palette in it.
    fn frame(h: &mut HeadlessUi, p: &mut Palette, events: Vec<egui::Event>) -> PaletteOutcome {
        let chord = palette_chord();
        let mut outcomes = Vec::new();
        let _ = h.frame(events, |ui| {
            outcomes.push(show(ui.ctx(), p, Some(&chord)));
        });
        outcomes.remove(0)
    }

    #[test]
    fn the_chord_that_opened_the_palette_does_not_close_it() {
        // The app opens the palette from this frame's key events, then shows
        // it in the same frame: that press must not toggle it shut again.
        let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
        let mut p = actions();
        assert_eq!(
            frame(&mut h, &mut p, vec![key_p(true)]),
            PaletteOutcome::Open
        );
    }

    #[test]
    fn holding_the_chord_keeps_the_palette_open_and_a_new_press_closes_it() {
        let mut h = HeadlessUi::new(egui::vec2(1440.0, 900.0));
        let mut p = actions();
        assert_eq!(
            frame(&mut h, &mut p, vec![key_p(true)]),
            PaletteOutcome::Open
        );
        // Still held: egui marks the next press a key-repeat.
        assert_eq!(
            frame(&mut h, &mut p, vec![key_p(true)]),
            PaletteOutcome::Open
        );
        assert_eq!(
            frame(&mut h, &mut p, vec![key_p(false)]),
            PaletteOutcome::Open
        );
        assert_eq!(
            frame(&mut h, &mut p, vec![key_p(true)]),
            PaletteOutcome::Close
        );
    }

    #[test]
    fn registered_sources_follow_the_actions() {
        let b = default_bindings();
        let cx = WindowFacts {
            bindings: &b,
            window_mode: jetty_config::WindowMode::Window,
            has_workspace: true,
            ..WindowFacts::empty()
        };
        let sources: Vec<Box<dyn PaletteSource>> =
            vec![Box::new(BuiltinSource), Box::new(Profiles)];
        let mut out = Vec::new();
        for src in &sources {
            src.entries(&cx, &mut out);
        }
        let mut p = Palette::new(out);
        assert_eq!(p.entries.len(), CommandId::ALL.len() + 1);
        assert_eq!(
            p.entries.last().map(|e| e.label.as_str()),
            Some("Profile: fish")
        );
        assert_eq!(
            first(&mut p, "fish"),
            PaletteTarget::Command(Command::NewTab)
        );
    }
}
