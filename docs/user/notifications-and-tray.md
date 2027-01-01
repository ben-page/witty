# The Overview, notifications and the tray

The Overview lists every workspace and terminal in one place, with each terminal's status. Witty also shows desktop
notifications when a terminal needs you, and a tray icon with a count. A small helper process, `witty-tray`, runs the
tray icon and the notifications, so both keep working when no Witty window is open.

## The Overview

Open it with the **Overview** button at the right end of the menu bar, from **Workspace → Open Overview**, with
**Ctrl+Shift+O** (rebindable as `open_overview`, see [Keyboard](keyboard.md)), from the command palette, or from the
tray menu. It opens as a sheet in the middle of the window you opened it from, over a dimmed window. Clicking outside
the sheet, Escape, the Overview button or Ctrl+Shift+O closes it; with a menu open, that click or Escape closes only
the menu. The list opens at the selected terminal, the one you were in, and Home goes to the top. While it is open, the
terminals behind it don't count as looked at: only the preview does. It needs no tray, so everything below is reachable
without one.

- **The badge** on the Overview button counts the terminals that need you (status Needs you) in every workspace,
  including detached ones. Muted terminals are left out. The badge is hidden at 0 and shows 99+ above 99.
- The button is drawn pressed while the Overview is open. A window that shows only the Overview has no button, and a
  window too narrow to fit it beside the menus hides it.
- **The first row** says when crash protection is off, and why, for as long as it is
  ([what to do](workspaces.md#after-a-crash-a-reboot-or-an-upgrade)).
- **Activity** and **Workspaces** share a terminal search. **Workspaces** also has a **Show** filter.
  Choose **[Manage](workspaces.md#workspace-manager)** or press **Ctrl+Shift+E** to open saved folders,
  filter workspaces by name or path, and manage scan roots. Switching back restores your terminal search.
  **[Messages](agents.md#messages-between-agents)** shows what your agents wrote to each other.
  On the toolbar, use **Tab** and **Shift+Tab** to reach the tabs, then **Left** and **Right** to move between
  Activity, Workspaces, Messages and Manage. In Messages and Manage, start typing to filter the list.
  Witty remembers the last terminal view and the Quiet and Recently closed folds for every window, also after
  a restart (in `client-state.json` under `~/.local/state/witty`). Show and the search last only while the window is
  open, so a filter left on never hides a terminal that needs you the next time. In a narrow window the toolbar takes
  two or three rows, so every control stays in reach; only the window's width moves them.
- **Search** (Ctrl+F, or click the box) matches a terminal's title, workspace, folder and branch, or the host or
  database it is on, case ignored, and a Recently Closed session's title or folder in the status view. It also finds
  sessions in folded sections. The box takes a paste (your Paste shortcut) and types nothing for a shortcut such as
  Alt+letter. A search holds at most 4,096 bytes; a notice above the list says when text was cut, until you delete some.
  Outside the preview, Escape clears a search; with none, it closes the Overview. With the keyboard in the preview,
  Escape goes to the terminal.
- **Activity** (the default) lists every terminal under its status: Needs you, Failed, Done, Working, Gone
  quiet, New output, in that order, each heading with its count. Empty headings are hidden. Idle sessions are under
  **Quiet**, folded until you open it. Within a heading, sessions keep their workspace, tab and pane order, so a row
  moves only when its status changes. A workspace's scratch terminal is listed after its tabs, titled "scratch".
  **Recently Closed** follows Quiet and starts folded. Open it to see the last 50 sessions, newest first.
  If you quit Claude Code before closing the shell, look for **Claude Code** and the conversation name when known.
  Select the session to [reopen it and choose whether to resume](shell-integration.md#recently-closed).
- In a wide list a row is one line: the workspace, the title, and at the right the folder (`~` for your home folder)
  and the branch. In a narrow list a row takes two lines: the title, then workspace · folder · branch. The
  [`[overview] rows`](settings.md#overview) setting can fix either. A terminal on
  [another machine](agents.md#on-another-machine) or in [a database](agents.md#in-a-database) shows no folder or branch:
  its title starts with the host or database, except for a scratch terminal, which is always titled "scratch".
- **Workspaces** lists workspaces as sections, each a card, with each terminal's status at the right. A card's
  header shows the workspace's name, its repository and branch (`witty · main`), and its window, or "detached". The
  repository is left out when the workspace is named after it. Terminals in several worktrees are grouped under a
  heading per worktree, and the header names only the repository; all in one worktree, they get no heading. Terminals
  of several repositories list the repositories' names. Two clones with one name show the folder that tells them apart
  (`work/witty · main` and `forks/witty · main`), and so do two worktrees. Terminals on a host over `ssh` or
  `mosh`, or in a database, are grouped under that instead (`build-box`, `staging (psql)`), and the header leaves them
  out. As with worktrees, headings appear only when the workspace's terminals are in more than one place; a local
  terminal outside any repository doesn't count, and neither does a scratch terminal. **Show** narrows the list to one
  status (All, Needs you, Failed, Done, Working, Gone quiet, New output).
- **Clear all**, under the list, marks every Done, Failed and New output session seen, in every workspace. It shows
  only when there is one.
- The **preview** shows the selected terminal live. Move the keyboard into it (Ctrl+Tab cycles the list, the toolbar and
  the preview) and what you type goes to that terminal. Moving through the list does not resize anything: the preview
  draws the terminal at its own size, cropped to the box if it is larger (with the keys in it, the view follows the
  cursor sideways). Stay on a terminal for half a second, or type or paste into it, and it is resized to fit the box,
  so you see all of it. A terminal showing in the same window behind the Overview is resized only when you type into
  it. When you select another row or close Overview, it gets its own size back; until then a window showing it shows
  it at its real size in the bottom-left corner of its pane. A full-screen program that doesn't redraw when resized
  stays cut off at the edge of the box. A window too small for a preview shows none: Ctrl+Tab skips it, and keys that were in it go to the list.
  Ctrl+Shift+O closes Overview.
  With Witty mode on, Ctrl+Shift+E opens Manage and Paste still pastes.
- **Dwell to mark seen:** a terminal in the preview is marked seen (clearing Done, Failed or New output) after the
  window has shown it for about a second, or as soon as you type into it. Moving the selection past a row does not mark
  it, and the selected row stays where it is, even when its status changes, until you move off it.
- **A single click** selects a row and shows it in the preview. It never switches your tab or raises another window.
  **A double click** opens the row, as Enter does.
- Enter opens the row; a terminal shown in another window raises that window. Shift+Enter moves the terminal alone to
  a new window (a workspace's only terminal just opens). Ctrl+Enter or the Menu key opens the row menu: Open, Move to
  New Window, Move to a workspace, Move to New Workspace, Move to *repo* workspace, Rename, Mark Seen, Mute, Watch,
  Close Terminal (see [moving](workspaces.md#workspaces) and [what counts as running](workspaces.md#known-limits)).
  Move to *repo* workspace names the workspace the terminal goes to, as [the move offer](workspaces.md#the-move-offer)
  does. A terminal that goes where this window does not show it leaves a message with a **Go to Workspace** button. A
  workspace row's menu has Open, unless it is this window's, and End Workspace
  ([ending a workspace](workspaces.md#ending-a-workspace)).

A window opened from the tray while no Witty window is open shows only the Overview, filling the window (its toolbar
has a **Close** button). Pick a detached workspace, or New Window, and it attaches in place. Closing the Overview
closes that window.

`witty --overview` opens the same window from a terminal or a launcher. With no Witty running, after a reboot say, it
starts Witty and shows Recently closed and any restored workspaces, without opening a shell you did not ask for.
While that window is open Witty keeps running; close it with nothing running and Witty exits. The tray alone never
keeps Witty running.

## Settings

In `~/.config/witty/config.toml`; the defaults are shown.

```toml
[notifications]
enabled = true          # master switch
when = "unfocused"      # "unfocused": only while no Witty window has focus, or "always"
needs_you = true
failed = true
done = true
gone_quiet = false
working = false
new_output = false
program = true          # notifications programs raise themselves (OSC 9, 99, 777;notify)

[tray]
enabled = true          # the tray icon
```

An unknown key or value is an error, like every other setting. Both tables follow the file as you save it: turning
`[tray] enabled` off removes the icon at once, and turning it on shows it again.

## Notifications

- Witty sends the workspace name in the notification header, for example `api | Witty`. Your desktop decides
  how to display the app name. The workspace also appears in the message.
- Each event is its own notification, so several stack. A terminal's notifications go away when you look at it (the
  moment its window has focus and shows it, or the Overview previews it) and when it ends. Clicking one raises that
  window and tab.
- **A Needs you notification stays on screen until you look at the terminal or dismiss it**, so it waits for you if
  you were away. It uses normal urgency, so Do Not Disturb still holds it back. Other notifications disappear after
  the time your desktop chooses and stay in its history. Some desktops ignore how long a notification asks to stay.
- With `when = "unfocused"`, nothing shows while you are looking at the terminal.
- Nothing is shown for terminals already waiting when Witty or the helper starts.
- **Mute** (a terminal's Overview row menu) silences it and leaves it out of the tray count; its status still shows.
  **Watch** notifies on every change into a state other than idle, whatever the per-state switches say.
- **Program notifications** are the ones a program raises itself. Try
  `printf '\033]777;notify;Build;done\007'`. A program notification and the Needs you it causes give one notification.
  At most 10 per terminal per 10 seconds are forwarded.
- Text from terminals is shown as plain text, cut to a safe length. Control characters, bidi controls and zero-width
  characters are removed from it, here and in the tray menu, because they are invisible and can make a title read as
  something else. Two are kept where they belong: the zero-width joiner and non-joiner stay between two characters that
  are not ASCII, so a joined emoji (a family, some flags) and Persian and Indic words show as written. At either end of
  the text, or beside an ASCII character or a space, they are removed too.

## The tray

The icon carries the count of terminals that need you. Its menu lists each workspace with its terminals (choose one to
jump to it, or reattach a detached workspace) and:

- **Open Overview**, **New Window**.
- **Clear All Notifications**.
- **Pause Notifications**: for 1 hour or until tomorrow (local midnight). **Resume Notifications** replaces it while
  paused.
- **Hide Icon**: until the next launch, or permanently (sets `[tray] enabled = false`).
- **Close All…**: asks first, listing what will end, then ends every terminal and quits.

At most 20 workspaces and 30 terminals are listed; "More in the Overview…" opens the rest.

## When config.toml has an error

With every window closed (or none showing a workspace), saving `config.toml` with errors shows one notification:
"config.toml has an error", or "config.toml has N errors", with the first error (its line, column and message) as its
text. Saving the same errors again does not announce them again, nor does an edit that only moves them to other lines.
A clean save withdraws the notification, even with a window open. Clicking it opens the Overview, the way the tray
icon does (an open Overview is raised); the window's notice shows the number of errors and the first one, and the
settings dialog's banner lists them ([settings](settings.md)).

While a window shows a workspace, that window's notice and the settings dialog report the errors and no notification
is shown; saving other errors then also withdraws a notification still on screen. While notifications are paused
(**Pause Notifications**), saving with errors shows nothing; errors held back by a pause are announced at the first
save after it, and a clean save still withdraws. When the tray starts again with no window open (after a crash, or
notifications turned back on), the errors already in the file are announced. Nothing is shown when
`[notifications] enabled = false`.

## What to install

Notifications need a notification service and the tray needs a StatusNotifierItem host. About three seconds after
Witty starts it checks, and tells you once if something is missing (and the Overview shows a standing line). The line
goes away when what is missing appears, and comes back if it goes.

The tray and notifications come from `witty-tray`, which `scripts/install.sh` installs ([installing](install.md)).

- **KDE Plasma**: both are built in.
- **GNOME**: install the AppIndicator and KStatusNotifierItem Support extension for the tray icon. Without it,
  everything stays reachable from **Workspace → Open Overview**.
- **Tiling window managers**: a bar with a tray (waybar, for example) and a notification daemon (mako or dunst).

## Turning the helper off

Set `WITTY_TRAY=0` in the environment that starts Witty and the server never starts the helper: no tray icon and no
desktop notifications, whatever the file says. Without a session bus, the helper says goodbye and is not restarted.

With both `[notifications] enabled = false` and `[tray] enabled = false`, the helper says goodbye too. Turning either
back on in the file starts it again, once: at once if a window with a workspace is open, otherwise when the next one
opens.

## When the helper stops

The server starts the helper again at once if it crashes or its connection to the session bus ends, and whenever a
window opens while none is running; at most 3 times in 10 minutes. The helper's errors go to the server's log,
`~/.local/state/witty/server.log`.

If the helper ends unexpectedly, the notifications it left on screen have no one to answer a click, so the next helper
closes them when it starts. It knows them from a record each helper keeps in its own file under
`$XDG_RUNTIME_DIR/witty/tray-notifications.d/`; the record lasts for the login session only, so a notification of another
program is not closed by mistake in a later session. Without a runtime folder the helper keeps no record and leaves such notifications.
