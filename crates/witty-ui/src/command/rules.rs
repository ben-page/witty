//! The rules the command table's rows share: what a command acts on in a
//! window, and why a shortcut is refused. Each reads [`WindowFacts`] only.

use witty_protocol::{TabId, TerminalId};

use super::{Command, WindowFacts, only_tab, opens_windows, tab_index};

/// Shown when a shortcut asks to move a window's only tab to a new window.
/// The executor's guard shows it too (for a tab, or a workspace's only
/// terminal, moved to a workspace).
pub const ONLY_ONE_TAB: &str = "This window has only one tab.";

/// The keyboard's terminal, in a window with a workspace.
pub(super) fn keys(f: &WindowFacts<'_>) -> Option<TerminalId> {
    f.key_target.filter(|_| f.has_workspace)
}

/// A program can highlight text from a drag without giving Witty a selection.
pub(super) fn copy_refusal(f: &WindowFacts<'_>) -> Option<&'static str> {
    (keys(f).is_some() && f.mouse_reporting && !f.has_selection)
        .then_some("Hold Shift while dragging to select terminal text.")
}

/// The focused pane, in a window with a workspace.
pub(super) fn focus(f: &WindowFacts<'_>) -> Option<TerminalId> {
    f.focused.filter(|_| f.has_workspace)
}

/// The active tab, in a window with a workspace.
pub(super) fn tab(f: &WindowFacts<'_>) -> Option<TabId> {
    f.active_tab.filter(|_| f.has_workspace)
}

/// The active tab and its index, in a window with a workspace.
fn tab_at(f: &WindowFacts<'_>) -> Option<(TabId, usize)> {
    let tab = tab(f)?;
    Some((tab, tab_index(f.tabs, tab)?))
}

/// Go to the tab at index `n` (named by its id), if there is one.
pub(super) fn go_to(f: &WindowFacts<'_>, n: usize) -> Option<Command> {
    let tab = f.tabs.get(n).filter(|_| f.has_workspace)?;
    Some(Command::SelectTab(tab.id))
}

/// What needs only a workspace.
pub(super) fn in_workspace(f: &WindowFacts<'_>, c: Command) -> Option<Command> {
    f.has_workspace.then_some(c)
}

/// Offered unless single window mode hides it.
pub(super) fn opens(f: &WindowFacts<'_>) -> bool {
    opens_windows(f.window_mode)
}

/// The active tab, when it is not the window's only one (and single window
/// mode is off): what Move Tab to New Window moves.
pub(super) fn tab_to_new_window(f: &WindowFacts<'_>) -> Option<TabId> {
    tab(f).filter(|_| opens(f) && !only_tab(f.tabs))
}

/// The keyboard's terminal when it is a pane in a split: not the scratch
/// terminal, not a pane alone in its tab (what Promote Pane to Tab moves).
pub(super) fn promotable_pane(f: &WindowFacts<'_>) -> Option<TerminalId> {
    keys(f).filter(|_| !f.scratch_has_keyboard && !f.focused_alone_in_tab)
}

pub(super) fn arrange(f: &WindowFacts<'_>, action: witty_protocol::PaneAction) -> Option<Command> {
    use witty_protocol::{PaneAction, PaneLayer};
    let term = promotable_pane(f)?;
    let current = f.tabs.iter().find(|t| Some(t.id) == f.active_tab)?;
    let layer = current.layer(term);
    let floating = matches!(layer, Some(PaneLayer::Float { .. }));
    let allowed = match action {
        PaneAction::Dock => layer.is_some(),
        PaneAction::Pin => floating,
        PaneAction::Float => {
            !floating
                && super::tab_terms(current).any(|t| {
                    t != term && !matches!(current.layer(t), Some(PaneLayer::Float { .. }))
                })
        }
        PaneAction::StackWith(_) => false,
    };
    allowed.then_some(Command::ArrangePane(term, action))
}

/// A context menu aims these at the pane clicked. The shortcut and palette
/// use the keyboard's pane. Both operations share the exact same edge rule.
pub(super) fn adjacent(f: &WindowFacts<'_>, dir: witty_core::FocusDir) -> Option<TerminalId> {
    let from = promotable_pane(f)?;
    witty_core::Layout::neighbor_in(f.split_rects, from.into(), dir).map(Into::into)
}

pub(super) fn swap(f: &WindowFacts<'_>, dir: witty_core::FocusDir) -> Option<Command> {
    Some(Command::SwapPanes(
        tab(f)?,
        promotable_pane(f)?,
        adjacent(f, dir)?,
    ))
}

/// Move the active tab one place left, unless it is the first.
pub(super) fn tab_left(f: &WindowFacts<'_>) -> Option<Command> {
    let (tab, from) = tab_at(f)?;
    Some(Command::MoveTab {
        tab,
        to: from.checked_sub(1)?,
    })
}

/// Move the active tab one place right, unless it is the last.
pub(super) fn tab_right(f: &WindowFacts<'_>) -> Option<Command> {
    let (tab, from) = tab_at(f).filter(|(_, from)| from + 1 < f.tabs.len())?;
    Some(Command::MoveTab { tab, to: from + 1 })
}

/// The window's only tab cannot move: say so (not in single window mode,
/// where the chord does nothing).
pub(super) fn only_tab_refusal(f: &WindowFacts<'_>) -> Option<&'static str> {
    let has_tab = tab_at(f).is_some();
    (opens(f) && has_tab && only_tab(f.tabs)).then_some(ONLY_ONE_TAB)
}
