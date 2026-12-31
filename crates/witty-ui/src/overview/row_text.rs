//! The text of the list: what each row shows (built with the rows, so
//! drawing formats nothing), the one-line or two-line mode, row heights and
//! tops, the Show labels and the row menu's labels. Row tops are set with
//! the texts and again when the line mode changes, never per frame.

use std::ops::Range;

use witty_config::RowLayout;
use witty_protocol::{AttentionView, OverviewView, StatusView, TerminalId, WorkspaceSummary};

use super::actions::RowAction;
use super::card;
pub(super) use super::card::{CARD_GAP, CARD_PAD, CardPart};
use super::list_state::Entry;
use super::model::listed_status;
use super::overlay_types::SHOW_FILTERS;
use super::row_types::{GroupBy, Place, Row, StateFilter};
use crate::status::marker;
use crate::toast::{offer_label, whole_offer_label};

/// A one-line row's height, in points.
pub(super) const ROW_H: f32 = 24.0;
/// A two-line row's height, in points (see [`two_lines`]).
pub(super) const ROW2_H: f32 = 38.0;
/// The list width from which `auto` rows take one line, in points.
const ONE_LINE_MIN: f32 = 520.0;
/// The longest folder a row shows, in characters (cut from the left).
const FOLDER_CHARS: usize = 32;

/// What a row shows, built with the rows.
#[derive(Debug, Default)]
pub(super) struct RowText {
    /// Indentation level: sections 0, terminals 1, terminals in a group 2;
    /// the status view's headings and terminals 0.
    pub(super) depth: u8,
    /// The text on the left.
    pub(super) main: String,
    /// The muted text: on the right (place, branch and marks, a closed
    /// session's folder), or after a heading (its count).
    pub(super) detail: String,
    /// The preview's heading when this row is previewed.
    pub(super) heading: String,
    /// A terminal of the status view: one line with columns or two lines.
    pub(super) by_status: bool,
    /// The status view's dim `workspace ›` before the title.
    pub(super) prefix: String,
    /// The status view's folder (`~` for home, cut from the left).
    pub(super) folder: String,
    /// The status view's branch (empty without git context).
    pub(super) branch: String,
    /// The second line in two-line mode: a status-view terminal's
    /// workspace · folder · branch, a workspace header's repo line · place;
    /// the missing parts left out. A notice's second line, if it has one,
    /// is shown in every mode, and so is what a terminal's agent asks.
    pub(super) sub: String,
    /// `sub` has what the terminal's agent asks the user: the row takes two
    /// lines in every mode.
    pub(super) asks: bool,
    /// A workspace header's repo line (see `model::repo_line`).
    pub(super) repo: String,
    /// Where the row sits in its workspace's card.
    pub(super) card: CardPart,
    /// A [`CARD_GAP`] goes above the row.
    pub(super) gap: bool,
    /// The workspace view's status word at the right (none when idle).
    pub(super) status_word: Option<&'static str>,
}

/// The heading of a status in the status grouping.
pub(super) fn status_heading(status: StatusView) -> &'static str {
    marker(status).map_or("Quiet", |m| m.label)
}

/// Whether rows take one line: always or never when the user says so,
/// else (`auto`) when the list is at least 520 points wide.
pub(super) fn one_line(layout: RowLayout, list_w: f32) -> bool {
    match layout {
        RowLayout::OneLine => true,
        RowLayout::TwoLine => false,
        _ => list_w >= ONE_LINE_MIN,
    }
}

/// Which rows take two lines; a notice with a second line always does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Lines {
    /// Status-view terminals: as the `[overview] rows` setting says.
    pub(super) status: bool,
    /// Workspace headers: whenever the list is narrow, whatever the setting
    /// (the header line would not fit).
    pub(super) header: bool,
}

/// Which rows take two lines in a list `list_w` points wide under the
/// `[overview] rows` setting `layout`: status-view terminals unless
/// [`one_line`]; workspace headers under 520 points, whatever `layout` says.
pub(super) fn lines(layout: RowLayout, list_w: f32) -> Lines {
    Lines {
        status: !one_line(layout, list_w),
        header: list_w < ONE_LINE_MIN,
    }
}

/// `cwd` for a row: under `home` it starts with `~`; longer than
/// `max_chars` characters it is `…` and its last `max_chars - 1`.
pub(super) fn short_folder(cwd: &str, home: Option<&str>, max_chars: usize) -> String {
    let path = crate::home_path::shorten(cwd, home);
    let n = path.chars().count();
    if n <= max_chars {
        return path.into_owned();
    }
    let Some(keep) = max_chars.checked_sub(1) else {
        return String::new();
    };
    let mut out = String::from('\u{2026}');
    out.extend(path.chars().skip(n - keep));
    out
}

/// A workspace header's text: its name, its place (`this window`,
/// `another window`, `detached`), its repo line, and the two-line header's second
/// line, `repo line · place` (`branch · place` for a `· branch` line).
fn header_text(t: &mut RowText, name: &str, repo_line: &str, place: Place, here: bool) {
    name.clone_into(&mut t.main);
    t.detail = match place {
        Place::Window(_) if here => "this window".to_owned(),
        Place::Window(_) => "another window".to_owned(),
        Place::Detached => "detached".to_owned(),
    };
    repo_line.clone_into(&mut t.repo);
    // On its own line, `· branch` loses its leading dot.
    let repo = repo_line.trim_start_matches('\u{b7}').trim_start();
    t.sub = if repo.is_empty() {
        t.detail.clone()
    } else {
        format!("{repo} \u{b7} {}", t.detail)
    };
}

/// Each row's text and card part, in row order, for rows built under
/// grouping `group` (every terminal of the status grouping is the status
/// view's, wherever it sits); `home` is the user's home folder.
pub(super) fn texts(rows: &[Row], group: GroupBy, home: Option<&str>) -> Vec<RowText> {
    let by_status = group == GroupBy::Status;
    rows.iter()
        .zip(card::card_parts(rows))
        .map(|(r, (card, gap))| {
            let mut t = RowText::default();
            match r {
                Row::Notice { text, detail } => {
                    t.main.clone_from(text);
                    t.sub = detail.clone().unwrap_or_default();
                }
                Row::Workspace {
                    name,
                    repo_line,
                    place,
                    here,
                    ..
                } => header_text(&mut t, name, repo_line, *place, *here),
                Row::Group { label, .. } => {
                    t.depth = 1;
                    t.main.clone_from(label);
                }
                Row::StatusHeader { status, count } => {
                    status_heading(*status).clone_into(&mut t.main);
                    t.detail = count.to_string();
                }
                Row::QuietHeader { count, .. } => {
                    status_heading(StatusView::Idle).clone_into(&mut t.main);
                    t.detail = count.to_string();
                }
                Row::Terminal {
                    title,
                    ws_name,
                    folder,
                    status,
                    asks,
                    branch,
                    attention,
                    grouped,
                    ..
                } => {
                    t.main.clone_from(title);
                    t.asks = asks.is_some();
                    let asks = asks.as_deref().unwrap_or_default();
                    if !ws_name.is_empty() {
                        t.heading = format!("{title} \u{2014} {ws_name}");
                    }
                    if by_status {
                        t.by_status = true;
                        t.prefix = format!("{ws_name} \u{203a}");
                        t.folder = folder
                            .as_deref()
                            .map_or_else(String::new, |f| short_folder(f, home, FOLDER_CHARS));
                        t.branch = branch.clone().unwrap_or_default();
                        let parts = [asks, ws_name.as_str(), &t.folder, &t.branch];
                        t.sub = parts
                            .iter()
                            .filter(|p| !p.is_empty())
                            .copied()
                            .collect::<Vec<_>>()
                            .join(" \u{b7} ");
                    } else {
                        t.depth = if *grouped { 2 } else { 1 };
                        let mut parts: Vec<&str> = Vec::new();
                        if let Some(b) = branch {
                            parts.push(b);
                        }
                        match attention {
                            AttentionView::Muted => parts.push("muted"),
                            AttentionView::Watched => parts.push("watched"),
                            AttentionView::Normal => {}
                        }
                        t.detail = parts.join("  ");
                        t.status_word = marker(*status).map(|m| m.label);
                        asks.clone_into(&mut t.sub);
                    }
                }
                Row::ClosedHeader { count, .. } => {
                    t.main = format!("Recently Closed ({count})");
                }
                Row::Closed { title, cwd, .. } => {
                    t.depth = 1;
                    t.main.clone_from(title);
                    t.detail = cwd
                        .as_deref()
                        .map_or_else(String::new, |f| short_folder(f, home, FOLDER_CHARS));
                }
            }
            if t.heading.is_empty() {
                t.heading.clone_from(&t.main);
            }
            t.card = card;
            t.gap = gap;
            t
        })
        .collect()
}

/// Whether a row takes two lines: a status-view terminal or a workspace
/// header as `lines` says, any other row when it has a second line, and a
/// terminal whose agent asks the user always.
pub(super) fn two_lines(t: &RowText, lines: Lines) -> bool {
    if t.by_status {
        lines.status || t.asks
    } else if t.card.is_header() {
        lines.header
    } else {
        !t.sub.is_empty()
    }
}

/// A row's height: [`ROW2_H`] when it takes two lines (see [`two_lines`]),
/// else [`ROW_H`]; plus a [`CARD_GAP`] above the row when it has one, and
/// [`CARD_PAD`] under a card's last row.
fn row_height(t: &RowText, lines: Lines) -> f32 {
    let line = if two_lines(t, lines) { ROW2_H } else { ROW_H };
    let gap = if t.gap { CARD_GAP } else { 0.0 };
    let pad = if t.card == CardPart::Last {
        CARD_PAD
    } else {
        0.0
    };
    gap + line + pad
}

/// Sets each entry's top in the list, in row order, under `lines`, and
/// returns the list's height.
pub(super) fn set_tops(entries: &mut [Entry], lines: Lines) -> f32 {
    let mut y = 0.0;
    for e in entries {
        e.top = y;
        y += row_height(&e.text, lines);
    }
    y
}

/// The entries any part of which is between `top` and `bottom`, given
/// their tops and the list's `height` (see [`set_tops`]).
pub(super) fn rows_in_view(entries: &[Entry], height: f32, top: f32, bottom: f32) -> Range<usize> {
    // Each entry's bottom is the next one's top; the last one's, the height.
    let n = entries.len();
    let rest = entries.get(1..).unwrap_or_default();
    let mut start = rest.partition_point(|e| e.top <= top);
    if start + 1 == n && height <= top {
        start = n;
    }
    let end = entries.partition_point(|e| e.top < bottom).max(start);
    start..end
}

/// A Show choice's name.
fn filter_name(f: StateFilter) -> &'static str {
    match f {
        StateFilter::All => "All",
        StateFilter::Only(s) => marker(s).map_or("Other", |m| m.label),
    }
}

/// The Show menu button's words for `filter` (the button draws its arrow).
pub(super) fn show_label(filter: StateFilter) -> String {
    format!("Show: {}", filter_name(filter))
}

/// The Show menu's entries: each choice's name with how many terminals it
/// matches.
pub(super) fn show_labels(view: Option<&OverviewView>) -> Vec<String> {
    let statuses: Vec<_> = view
        .into_iter()
        .flat_map(|v| &v.workspaces)
        .flat_map(|w| {
            w.tabs
                .iter()
                .flat_map(|t| &t.terminals)
                .chain(&w.scratch_terminal)
        })
        .map(|t| listed_status(&t.view))
        .collect();
    SHOW_FILTERS
        .iter()
        .map(|f| {
            let n = match f {
                StateFilter::All => statuses.len(),
                StateFilter::Only(s) => statuses.iter().filter(|x| *x == s).count(),
            };
            format!("{}  {n}", filter_name(*f))
        })
        .collect()
}

/// A row menu entry's label; `homes` is the window's workspace list.
pub(super) fn action_label(
    a: RowAction,
    view: &OverviewView,
    homes: &[WorkspaceSummary],
) -> String {
    match a {
        RowAction::OpenGit => "Git Client".to_owned(),
        RowAction::Open | RowAction::OpenWorkspace => "Open".to_owned(),
        RowAction::MoveToNewWindow => "Move to New Window".to_owned(),
        RowAction::MoveToWorkspace(id) => {
            let name = view
                .workspaces
                .iter()
                .find(|w| w.id == id)
                .map_or("workspace", |w| w.name.as_str());
            format!("Move to \u{201c}{name}\u{201d}")
        }
        RowAction::MoveToNewWorkspace => "Move to New Workspace".to_owned(),
        RowAction::MoveToRepoWorkspace(term) => {
            let (repo, name) = repo_and_name(view, term);
            offer_label(repo, name, homes)
        }
        RowAction::EndWorkspace => "End Workspace".to_owned(),
        RowAction::Rename => "Rename\u{2026}".to_owned(),
        RowAction::MarkSeen => "Mark Seen".to_owned(),
        RowAction::Mute => "Mute".to_owned(),
        RowAction::Unmute => "Unmute".to_owned(),
        RowAction::Watch => "Watch".to_owned(),
        RowAction::Unwatch => "Unwatch".to_owned(),
        RowAction::End => "Close Terminal".to_owned(),
        RowAction::Restore => "Restore".to_owned(),
    }
}

/// [`action_label`] with the whole name, for an entry whose label cuts it.
pub(super) fn whole_action_label(
    a: RowAction,
    view: &OverviewView,
    homes: &[WorkspaceSummary],
) -> Option<String> {
    let RowAction::MoveToRepoWorkspace(term) = a else {
        return None;
    };
    let (repo, name) = repo_and_name(view, term);
    whole_offer_label(repo, name, homes)
}

/// The id and name of the repo terminal `term` is in.
fn repo_and_name(view: &OverviewView, term: TerminalId) -> (&str, &str) {
    super::actions::repo_of(view, term)
        .map_or(("", "repo"), |c| (c.repo.as_str(), c.repo_name.as_str()))
}
