//! The rules the command table's rows share: what a command acts on in a
//! window, and why a shortcut is refused. Each reads [`WindowFacts`] only.

use jetty_protocol::TerminalId;

use super::{Command, WindowFacts, only_tab, opens_windows};

/// Shown when a shortcut asks to move a window's only tab to a new window.
/// The executor's guard shows it too (for a tab, or a workspace's only
/// terminal, moved to a workspace).
pub const ONLY_ONE_TAB: &str = "This window has only one tab.";

/// The keyboard's terminal, in a window with a workspace.
pub(super) fn keys(f: &WindowFacts<'_>) -> Option<TerminalId> {
    f.key_target.filter(|_| f.has_workspace)
}

/// The focused pane, in a window with a workspace.
pub(super) fn focus(f: &WindowFacts<'_>) -> Option<TerminalId> {
    f.focused.filter(|_| f.has_workspace)
}

/// The active tab's index, in a window with a workspace.
pub(super) fn tab(f: &WindowFacts<'_>) -> Option<usize> {
    f.active_tab.filter(|_| f.has_workspace)
}

/// Go to the tab at index `n`, if there is one.
pub(super) fn go_to(f: &WindowFacts<'_>, n: usize) -> Option<Command> {
    (f.has_workspace && n < f.tabs.len()).then_some(Command::SelectTab(n))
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
pub(super) fn tab_to_new_window(f: &WindowFacts<'_>) -> Option<usize> {
    tab(f).filter(|_| opens(f) && !only_tab(f.tabs))
}

/// The keyboard's terminal when it is a pane in a split: not the scratch
/// terminal, not a pane alone in its tab (what Promote Pane to Tab moves).
pub(super) fn promotable_pane(f: &WindowFacts<'_>) -> Option<TerminalId> {
    keys(f).filter(|_| !f.scratch_has_keys && !f.focused_alone_in_tab)
}

/// Move the active tab one place left, unless it is the first.
pub(super) fn tab_left(f: &WindowFacts<'_>) -> Option<Command> {
    let from = tab(f)?;
    Some(Command::MoveTab {
        from,
        to: from.checked_sub(1)?,
    })
}

/// Move the active tab one place right, unless it is the last.
pub(super) fn tab_right(f: &WindowFacts<'_>) -> Option<Command> {
    let from = tab(f).filter(|from| from + 1 < f.tabs.len())?;
    Some(Command::MoveTab { from, to: from + 1 })
}

/// The window's only tab cannot move: say so (not in single window mode,
/// where the chord does nothing).
pub(super) fn only_tab_refusal(f: &WindowFacts<'_>) -> Option<&'static str> {
    let has_tab = tab(f).is_some_and(|i| i < f.tabs.len());
    (opens(f) && has_tab && only_tab(f.tabs)).then_some(ONLY_ONE_TAB)
}
