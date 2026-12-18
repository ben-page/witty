# 0031. Single window mode and the launch handoff

- Status: Accepted (2026-12-09, the owner approved single window mode in the UI feedback round); revised 2026-12-15 (#644); revised 2026-12-16 (#185, #183); revised 2026-12-17 (#695)
- Date: 2026-12-09
- Deciders: owner, Claude session

## Context
The owner wants one window that switches between workspaces and never opens a second window. Spec §7.7 has two
window modes: one workspace per window (`window`) and the workspace switcher (`switcher`). In switcher mode many paths
still open a window: New Window, opening a detached workspace, Move Tab to New Window, a tab dropped outside the
window, `new_terminal = "window"`, the tray's opens, the server's `OpenWindow` deliveries, and running `witty` again.

Each window is its own client process (ADR-0014), so running `witty` always starts a new process. To show nothing, the
new process must learn, before it opens a window, that a window already exists, and hand its request over. This
refines ADR-0014's launch: one process per window still holds, but a launch may end without a window. The wire is
append-only and versioned (ADR-0012, ADR-0029).

## Decision
- **A third `window_mode` value, `single`** (`[workspaces] window_mode`; the default stays `window`). It is the switcher
  plus one rule: nothing opens a second window. On the wire, `WindowModeView::Single` is sent in `ClientPrefs`;
  `WindowMode::switches()` is true for it as for `Switcher`.
- **Every open goes to the window instead.** New Window starts a new workspace in this window; opening a detached
  workspace shows it here; Move Tab to New Window, and a tab dropped outside every window, move the tab to a new
  detached workspace, and the window stays where it is and says where the tab went, with a button that goes there
  (ADR-0028, D6); `new_terminal = "window"` opens tabs. New Window, Open in New Window and Move Tab to New Window are
  left out of the menus, the row menus and the palette.
- **The server's `open_window` is the one place it sends `OpenWindow`**, so the rule holds for every path. A window in
  single window mode gets `Placed` instead (the workspace stays detached). From the tray, when the window used most
  recently is in single window mode, it shows the workspace in place and is raised; otherwise the tray opens one.
- **Only a window in single window mode is switched, by its own word.** The window used most recently decides, whatever
  another window's mode is (`Connections::single_window_target`). One that has not sent its `ClientPrefs` yet takes a
  launch's handoff, since the launch read `single` from the settings, but not the tray's open. A window that attached
  by a handoff counts as in single window mode until it says otherwise, so a double click on Witty's icon opens one
  window.
- **"The window used most recently" is `Router::last_focused_window()`**: the window, with or without a workspace, that
  last reported `WindowFocused { focused: true }`. No new message and no per-frame traffic.
- **The launch handoff.** A client in single window mode reads the mode from its own `config.toml` before it shows
  anything, and attaches with `AttachTo::Handoff { request, activation_token }` (protocol 17). `HandoffRequest` is
  `Raise` (a plain `witty`), `NewWorkspace` (`witty --new-workspace`) or `Workspace(id)` (`witty --attach-workspace`).
  - When `last_focused_window()` may be switched (the rule above), the server carries out the request there, raises it
    with the launch's activation token, and answers `ServerMsg::HandedOff`; the connection closes and the process exits
    with no window.
    A `Raise` to a window showing only the Overview first gives it a workspace, as `AttachTo::Default` would; a
    `Workspace` shown in another window raises that window instead, whatever its mode.
  - Otherwise, the same connection attaches as the request maps (`Default`, `NewWorkspace`, `Workspace`),
    and the process goes on to show its window.
    This includes a new or detached workspace when switching would hide the workspace of a window protected
    after an aborted upgrade (ADR-0055). The launch can open a second window even in single window mode.
    Plain raises, already visible workspaces and a target window with no workspace still allow handoff.
  - A `Raise` that finds no such window after an upgrade waits for the relaunched windows, as a plain attach does
    (ADR-0055). Once they are back it looks for a window again, so it is handed to one of them, or to the window of a
    launch that waited before it. When they do not come back in time, it opens a window of its own.
  - The client waits at most `HANDOFF_WAIT` (2 s) for the answer before it shows its window; a late `HandedOff` then
    closes it.
- **A launch handed off while an upgrade runs comes back as a window of its own** (#644), with the launch it asked
  for. The server relaunches the waiting launch with the flags of its request and `--relaunched`, and a relaunched
  window never hands off (ADR-0055). Handing off again would need a relaunch flag every later client must parse, for
  a launch made within the few seconds an upgrade takes; the owner accepted the second window instead.
- **`witty --overview` and the tray's attach are exempt:** they open as in the other modes.
- **Windows already open stay open** when the mode is turned on live; nothing closes them. New opens go to the window
  used most recently once it says it is in this mode.

## Alternatives considered
- **A separate `single_window = true` flag beside `window_mode`.** Rejected: the modes are mutually exclusive, and a
  flag allows the meaningless `window_mode = "window"` with `single_window = true`.
- **Tracking the window used most recently with per-frame or periodic messages.** Rejected: `WindowFocused` already
  says it.

## Consequences
- Launching `witty` in single window mode costs one extra round trip before any window appears (bounded by
  `HANDOFF_WAIT`), and a process start that shows nothing.
- Any new path that would open a window must go through `Router::open_window` (server) or check single window mode
  (client), or the mode leaks a second window. The one accepted exception is a launch handed off during an upgrade.
- A protocol-16 server cannot hand off: v1.0 speaks one version, so there is no fallback for it (ADR-0029).
- `ServerMsg::HandedOff` is a link state (`ConnState::HandedOff`) the banner ignores.

## Revisions
- 2026-12-17 (#695). Added the abort exception to “The launch handoff”. A protected window has to refuse
  a switch that would hide its work. Answering `HandedOff` in that case lost the requested launch.
- 2026-12-15 (#644). Decision, "The launch handoff", added: the item on a launch handed off while an upgrade runs;
  it replaced nothing. Consequences, the bullet on new paths that open a window, replaced: "or the mode leaks a second
  window." Why: a launch that waited for the upgrade is relaunched as a relaunched window, which never hands off, so
  the mode opened a second window; the owner accepted that rather than add a relaunch flag.
- 2026-12-16 (#185). Decision, the item on `open_window`, replaced:

  > From the tray, while any window is in single
  > window mode, the window used most recently shows the workspace in place and is raised; with no window open, the
  > tray still opens one.

  Decision, "The launch handoff", replaced:

  > With a window open, the server carries out the request in `last_focused_window()`, raises it with the launch's
  > activation token, and answers `ServerMsg::HandedOff`; the connection closes and the process exits with no window.

  > a `Workspace` shown in another window raises that window instead.

  > With no window open, the same connection attaches as the request maps

  Decision, "Windows already open stay open", replaced:

  > New opens go to the window
  > used most recently.

  Added: the item "Only a window in single window mode is switched, by its own word". Why: while the mode is changed
  live, the window used most recently could be back in window mode and still be switched, because another window had not
  said so yet. Added too, in "The launch handoff": the sub-item on a `Raise` that waits for the relaunched windows.
  Why: two launches that waited (a double click just after an upgrade) each opened a window.
- 2026-12-16 (#183). Decision, "Every open goes to the window instead", replaced:

  > Move Tab to New Window, and a tab dropped outside every window, move the tab to a new
  > detached workspace and the window stays where it is;

  and the item on `open_window`, replaced:

  > A window in
  > single window mode is told nothing (the workspace stays detached).

  Why: the tab vanished from the window without a word.
