# 0057. A workspace that ends leaves a switching window showing another

- Status: Accepted
- Date: 2026-12-13
- Deciders: owner (approved the boundaries below on 2026-12-13), Claude session

## Context
A window in switcher or single window mode closed when its workspace ended, though another workspace was detached
(#554). End Workspace switched such a window to the most recently detached workspace before ending its own, but `exit`
in the last tab, closing the last tab or pane, and dropping the only tab on another window did not: the core emitted
`Effect::CloseWindow` for the window whatever its mode. Item 7 of
`docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md` sets the rule: however a workspace ends, a
switching window stays open and shows the most recently detached workspace, and closes only when none is detached; a
window in window mode closes. The owner ruled on 2026-12-13 that the rule covers a dropped only tab too.

## Decision
- **Every way a single workspace ends goes through `Model::retire_if_empty`** (`crates/witty-core/src/lifecycle.rs`): a
  terminal exits or is closed, a tab or pane closes, End Workspace, a tab moved out of the workspace.
- **The core reports, the router decides.** `retire_if_empty` emits `Effect::WorkspaceEnded { workspace, window }` for
  the window that showed the workspace. `witty-core` stays ignorant of window modes. Quit and End Everything and a
  restart's end keep `Effect::CloseWindow`.
- **The router's handler is an attach, not a swap** (`Router::workspace_ended`,
  `crates/witty-server/src/router/end_workspace.rs`). When the effect arrives the model already shows nothing in the
  window, so `Model::switch_window` (which needs a current workspace) cannot run, and `Router::attach_empty_window`
  accepts only an empty window's connection. When the window's mode switches and a workspace is detached, the handler
  takes the model step an empty window takes (`Model::attach_window_to` with the most recently detached workspace) and
  the connection step a switch takes (its `Shows` names that workspace; a drop pending from the window is cancelled).
  The queued `WorkspaceChanged` sends the view through `Router::refresh`, which resets the connection's terminal sets.
  It does not tell the tray helper a window attached: this window was open all along. Otherwise the window closes.
- **Which workspace:** the last entry of `Model::detached()`, the model's own most-recently-detached order (a restored
  "recovered" workspace sits where restore placed it). A workspace another window shows is never taken. The switch
  shows no notice, as End Workspace's switch showed none (#183 is the related ask for single window mode).
- **A connection that is gone or marked overflowed takes no workspace:** it is not given one and is let go at
  the turn's detach point (one already gone has nothing to close), so the detached workspace stays detached rather
  than shown in a window being let go.
- **End Workspace goes through the same effect:** `Router::end_workspace` no longer switches before ending.
- **The client needs no protocol change.** The server already switches windows without their asking (End Workspace
  from another window's Overview, a placed tab followed, the tray in single window mode), and the client takes a view
  of any workspace.

## Alternatives considered
- **Rejected: the core learns window modes.** It works, but pulls a client preference into the pure core
  (`docs/engineering/standards.md` §1).
- **Rejected: switch the window before each command that may end a workspace**, as End Workspace did. That is the
  pattern that missed `exit`: every path that empties a workspace has to repeat it.
- **Rejected: pick by `detached_at`.** A second notion of "most recent" beside the list the model keeps.
- **Rejected: reuse `Router::attach_empty_window`.** It needs the connection's role faked to an empty window first, and
  it re-sends the lists and tells the tray helper a window attached, though this window was open all along.
- **Rejected: attach a workspace to a connection that is gone or marked overflowed.** The workspace would be shown in
  no live window and missing from the detached list until the connection is let go.
- **Rejected: `window: Option<WindowId>` on every retirement.** The router would match a case that needs nothing; a
  detached workspace that ends emits neither `WorkspaceEnded` nor `CloseWindow`.
- **Not now: a notice on each switch.** Copy the owner has not seen; #183 covers telling the user where things went.

## Consequences
- A new path that empties a workspace gets the rule by calling `retire_if_empty`; one that removes a workspace another
  way bypasses it.
- A switching window changes workspace without asking when its own ends, which the client already handles for the
  other server-driven switches.
- `Effect::CloseWindow` now means "everything ends". `ServerMsg::WindowClosed` reaches a window whose workspace ended
  only in window mode, or with nothing detached.
- ADR-0014's drop rule is revised to point here: the source window of a dropped only tab does what this ADR says.
- Tests: `crates/witty-server/src/router/end_workspace/tests.rs`, the claimed-drop tests in
  `crates/witty-server/src/router/windows/tests.rs`, and
  `exit_in_the_last_tab_in_single_mode_shows_the_detached_workspace` (`crates/witty-server/tests/workspaces.rs`); the
  core's in `crates/witty-core/src/lifecycle/end.rs`.
