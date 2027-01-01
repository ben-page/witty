# Keyboard

Witty offers shortcuts, menu chords and the command palette (Ctrl+Shift+P). **Witty mode** (Ctrl+Shift+L) switches Witty's own keys on and off: while it is off, every
key goes to the program. Every command in the menus is also in the palette, with or without a shortcut, along with a
Move Pane to Workspace row for each workspace the focused pane can move to. In a window with no workspace (one that
shows only the Overview), the palette lists only the commands that can run there. In a window with a workspace, a
command that cannot act now is greyed; it still matches your search, but the arrows and Enter skip it.

A name from the server (a tab, a workspace, a closed session) is cut to 48 terminal columns with "…" in the menus, the
palette, the workspace picker's list and the Quit All text; a closed session's folder is cut to 32 columns, keeping
the end of the path. Rest the mouse on a cut row in a menu, the palette or the picker's list to see the whole text. A
key press hides it until the mouse moves again. A tab's title on the tab bar and the workspace's name on the picker
button are cut by width. No cut splits a character from its accents or a joined emoji.

## Witty mode

Witty mode is the app-wide switch for Witty's own keys. It is on by default.

- **On**: Witty's shortcuts, menu chords and menu mode work.
- **Off**: every key goes to the program, as in a plain terminal. Witty's shortcuts, menu chords and the Alt tap do
  nothing. What stays: the Witty mode toggle itself, the mouse, and everything that owns the keyboard while it is
  open: dialogs (the palette and Settings), the search bar, select mode, resize mode's arrows, and the Overview's list,
  search box and close chord. The Overview's search box keeps Paste; its preview types the Paste chord into its
  terminal.

Turn it on or off with **Ctrl+Shift+L** (`toggle_witty_mode`), with Edit > Witty Mode, or by clicking the **Witty
mode** pill at the right of the menu bar, left of the Overview button. The pill is filled when Witty mode is on and
outlined and dim when it is off; its tooltip names the toggle's chord. It shows in every window when it fits.

The toggle works over the terminals and over the Overview (its list, search box and preview), in both states, once per
press. Dialogs, the search bar and select mode keep their own keys. The state is remembered between runs and applies to
every window at once. A menu that was already open when Witty mode turned off stays usable until it ends as usual.

## Menu chords and menu mode

A menu chord opens a menu from the keyboard: **Ctrl** or **Alt** plus the menu's letter. Then plain letters pick the
entry, with no modifier.

1. Press Ctrl or Alt with a menu's letter: **f**ile, **e**dit, **p**ane, **t**ab, **w**orkspace, **h**elp.
   Ctrl+Shift and Alt+Shift with a letter are never menu chords: that is where the direct shortcuts live
   (Ctrl+Shift+T is New Tab). **Ctrl+Alt** with a letter is never one either (it is how some layouts type AltGr
   characters).
2. Each entry shows its letter. Press it to run the entry, or to open its submenu. Shift is ignored on these letters.
3. The arrow keys move the highlight and Enter runs it.
4. **Esc** backs out one level; from the bar it closes the menus.

Rules:

- A key with Ctrl or Alt that is not a menu chord goes on to the direct shortcuts and the program. **Ctrl+C, Ctrl+D
  and Ctrl+Z** always reach the program.
- While a menu is open, a Ctrl or Alt key closes it and goes on to the program or to the direct shortcuts; it never
  switches to another menu. Pressing Ctrl, Alt, Shift or Super alone does not close a menu. A held chord does not
  repeat, so a held Ctrl+T keeps its menu open.
- No chord opens a menu while an input method shows a preedit, or while a dialog, the search bar or select mode has
  the keyboard: those keep their own keys.
- Menu chords work over the Overview, except Ctrl+F in its list and search box, which is the Overview's search. Over
  its preview, Ctrl+F opens File, as over a pane.
- The Alt tap: tap and release **Alt** on its own to enter menu mode. (Alt together with another key, or with Ctrl or
  Shift, is not a tap.) Each menu title then shows its letter in a box; press one to open that menu.
- `menu_mode` is the same mode as an action. It has no default chord; bind it by hand if you want one (below).

While a menu is open from a chord, the Alt tap or `menu_mode`, plain keys belong to the menus and none reaches the
terminal; a Ctrl or Alt key closes the menu and goes on to the program, as above. A held letter, digit, Enter or Esc
does not repeat; held arrows keep moving the highlight. A breadcrumb after the titles shows where you are in menu mode.

The menus also close when you tap Alt again, press the `menu_mode` chord again, the window loses focus, a dialog
opens, the Overview opens or closes (from the tray, for example), or you click outside the menus.

The mouse works in the menus too: a click on a submenu entry opens it, and a click inside an open submenu runs the
entry.

The menu bar sits at the top of the window, or at its bottom with `[menus] position = "bottom"` (Settings > Tabs &
Windows > Menu bar position). At the bottom its menus open upward, their entries in the usual order, and the chords,
menu mode and the letters work as at the top. A submenu opens beside its entry and upward, ending level with its
entry, except in a small window: with no room for it on either side of its menu it opens over the menu, and with
under about two rows of room above its entry it is moved down over the bar.

### Letters

The letters are fixed (listed below) and stay put whatever the window shows: an entry that cannot run now is shown
greyed, not removed, so its letter stays. The built-in letters are pinned by a test.

Menu letters: File **f**, Edit **e**, Pane **p**, Tab **t**, Workspace **w**, Help **h**. Entries, in the menu's
order:

- **File**: New Window **n**, Git Client **g**, File Browser **b**, Command Palette **p**, Settings **s**, Close Window **c**, Quit and End Everything
  **q**.
- **Edit**: Copy **c**, Paste **p**, Paste Raw **r**, Select All **a**, Find **f**, Select Mode **m**,
  Previous Prompt **v**, Next Prompt **n**, Previous Failed Command **e**, Scroll Command to Top **t**, Select Command Output **u**,
  Copy Last Output **l**, Quick Select **q**, Font Bigger
  **b**, Font Smaller **s**, Font Reset **0**, Save Font Size as Default **d**, Witty Mode **w**.
- In **Pane**, use Split Right **s**, Split Down **d**, Split with Profile **w**, Resize Panes **r**,
  Zoom Pane **z**, Stack with **t**, Float **o**, Pin **i**, Dock **k**, Broadcast Input **b**,
  Focus Pane **f**, Swap Pane **n**, Promote Pane to Tab **p**,
  Move Pane to Workspace **m**, Activity panel **a** or Close Pane **c**.
  In Focus Pane and Swap Pane use Left **l**, Right **r**, Up **u** or Down **d**.
- **Tab**: New Tab **n**, New Tab with Profile **w**, Rename Tab **r**, Close Tab **c**, Close Other Tabs **o**, Move
  Tab Left **h**, Move Tab Right **l**, Move Tab to New Window **m**, Go to Tab **g**, Reopen Last Closed **e**,
  Recently Closed **y**, Tab Position **p**.
- **Workspace**: New Workspace **n**, Save Layout **l**, Open Layout **u**, Rename Workspace **r**, End Workspace **e**, Switch to Workspace **w**,
  Workspace Manager **a**, Open Overview **o**, Move Tab to Workspace **m**, Scratch Terminal **s**, Promote Scratch to Tab **p**.
- **Help**: Keyboard Shortcuts **k**, User Guides **u**, Tab markers **m**, About Witty **a**.

In a submenu that lists items (profiles, tabs, workspaces, closed tabs), the letters are the digits 1 to 9. In Tab
Position, **t** is Top and **b** is Bottom.

### Hints

Faint letters show in the menu bar and in menus. They light up after you hold Ctrl or Alt alone for about 150 ms. A key
press, a click, or leaving the window while Ctrl or Alt is held puts them out until you release Ctrl or Alt and press it
again. No letters light while a dialog (the palette, Settings), the search bar or select mode is open. While Witty mode
is off the letters are hidden but keep their space, so nothing moves.

### Settings

In the `[menus]` table of `config.toml` (see [settings](settings.md)):

- `alt_tap` (default `true`): an Alt tap enters menu mode. Set `false` to turn the tap off.
- `chord_modifiers` (default `["ctrl", "alt"]`): Ctrl or Alt plus a menu's letter opens that menu. Give `["ctrl"]` to
  leave Alt to the shell, or `[]` for no menu chords. Settings > Keyboard > Menu shortcut keys has a box for each.
  Ticking one that would make shortcuts menu chords (Alt while `find = "alt+f"`) asks first, under the row: "Alt+F is
  used by Find. Clear it?" Clear ticks it and leaves those actions with None and those profiles Automatic; Cancel
  changes nothing, and Escape closes the question like Cancel. Unticking never asks. While `[keys]`, `[[profiles]]` or
  `[menus]` has an error in the file, the row is read-only.
- `hints` (default `"always"`): `"never"` shows no faint letters in the bar or in a menu opened with the mouse; menus
  opened from the keyboard still show their letters, and menu mode still lights the bar's. With `"never"` no room is
  kept for the letters, so the titles move aside when menu mode shows them.
- `position` (default `"top"`): `"bottom"` puts the menu bar at the window's bottom edge, below a bottom tab bar.

To enter menu mode with F10, bind it by hand:

```toml
[keys]
menu_mode = "f10"
```

## Reviewing Git changes

Press **Ctrl+Shift+G** for Git Client or **Ctrl+Shift+B** for File Browser.
Both commands are also in the File menu and command palette.
In a [Git tab](workspaces.md#git-tabs), search and filter fields take text directly.
A hidden terminal does not receive it.

- In History, click a commit and Ctrl-click a second one (Command-click on macOS) to
  [compare them](workspaces.md#compare-commits). Double-click a commit to browse its tree.
  With a commit menu open, **Ctrl+Alt+Shift+B** starts a branch and **Ctrl+Alt+Shift+G** starts a tag.
  In **Search history**, press **Enter** in a field to apply a search.
- In a diff, click a line and use **Up** and **Down** to move. Hold **Shift** to extend the
  selection. **Ctrl+C** copies selected lines. The **Copy** button copies the whole preview.
- In the diff's **Find** field, **Enter** moves to the next match, **Shift+Enter** to the previous
  one and **Escape** closes the field.
- While viewing source or blame, type a line number in **Line** and press **Enter** to jump to it.

## Search

**Ctrl+Shift+F** (`find`, Edit > Find...) opens the search bar at the top-right corner of the focused pane. It
searches the screen and the scrollback of that terminal.

- Type to search; every match on screen is tinted, and the current match more strongly. Nothing you type reaches the
  shell while the bar is open.
- **Enter** (Find Next) goes to the next match toward older text, **Shift+Enter** (Find Previous) back toward newer
  text; the view scrolls to it. At either end the search wraps once and the bar shows "Wrapped".
- **Alt+R** turns regular expressions on or off (the bar shows `.*` when on). An invalid pattern shows "Invalid
  pattern". Without regex the query is literal. A query with no capital letters ignores case; one with a capital
  letter matches case.
- **Ctrl+Shift+V** (the `paste` chord) puts the clipboard into the query, **Ctrl+Shift+C** (the `copy` chord) copies
  the window's selection.
- A search holds at most 4,096 bytes; a notice under the query says when text was cut, until you delete some.
- **Esc**, or the Find chord again, closes the bar. It also closes when you click another pane, switch tab, open a
  dialog or the Overview, or the window loses focus.

## Select mode

**Ctrl+Shift+M** (`select_mode`, Edit > Select Mode) selects and copies text with the keyboard. A block cursor
starts on the terminal's cursor; every key belongs to the mode and nothing reaches the shell.

| Key | Does |
|---|---|
| Arrows | Move the cursor one cell or row; past the top or bottom of the screen the view scrolls |
| Ctrl+Left / Ctrl+Right | Move by word |
| PageUp / PageDown | Move a page |
| Home / End | Go to the start or end of the row |
| Shift + any of these | Extend the selection from where it began |
| Enter, or Ctrl+Shift+C | Copy the selection and leave the mode |
| Esc, or Ctrl+Shift+M | Leave the mode |

The mode also ends when you click in a pane (mouse selection takes over), the window loses focus, a dialog or the
Overview opens, you switch terminal, or the program switches screen (for example starting `vim`). Scrolling the
wheel keeps the mode on.

Keys pressed while the view is still scrolling to the cursor wait and apply in order. At most eight wait; a key pressed
beyond that is ignored until they have applied.

A selection larger than 63 MiB, made with the keyboard or the mouse, is not copied; a notice says so.

## Shell commands and Quick Select

Open **Edit**, the command palette or a terminal's right-click **Shell** submenu. All seven actions
start without a shortcut. You can [bind keys](#remapping) for any of them.

- **Previous Prompt** and **Next Prompt** jump between marked prompt rows. When you scroll back,
  the search starts from the top row. At the live screen it starts from the cursor or the prompt
  you just jumped to.
- **Previous Failed Command** jumps the same way, but only to commands that
  [failed](shell-integration.md#failed-commands).
- **Scroll Command to Top** brings the current command's prompt as close to the top as history allows.
- **Select Command Output** selects the marked output of the current command. Use **Ctrl+Shift+C**
  to put the selection on the clipboard.
- **Copy Last Output** copies the output at the live cursor, stepping back one command at a new
  prompt. This works even while you browse older output.

These six actions need shell integration that marks prompts and commands with OSC 133 or OSC 633.
Witty can only use marks still in scrollback. An agent's activity panel has separate records.

**Quick Select** labels visible links, paths, hashes and IP addresses with letters. Type the label
to copy the text. Hold **Shift** while typing a link's label to open it with the same checks as
Ctrl+click. **Backspace** clears the first letter of a two-letter label. **Esc** cancels. Witty labels
up to 676 matches. It skips a match if another pane covers any part of it or the program
conceals any of its characters. If the screen changes, press **Esc** and run Quick Select again for fresh labels.
You can use Quick Select without shell integration. Add copy-only labels with
[`quick_select_patterns`](settings.md#selection).

## Mouse

- **Click** a pane to give it the keyboard. With panes split, the others are dimmed slightly and show a hollow cursor
  ([`[panes] unfocused_dim`](settings.md#panes)).
- **Drag** to select text. **Double-click** selects a word (a whole URL, path or `--flag=value`; the characters that
  count are [`[selection] word_chars`](settings.md#selection)), **triple-click** a whole line. Hold the pointer above
  or below the pane while dragging to keep scrolling; the farther, the faster.
- **Ctrl+Alt+drag** selects a block: the rectangle between where you press and where you let go. It copies one line
  per row, cut at the block's columns; a wide character cut by an edge is copied whole.
- **A finished mouse selection** becomes the primary selection, and a **middle click** pastes the primary selection.
- **Programs that use the mouse** (vim with `mouse=a`, htop, tmux) get your clicks, drags and the wheel. Hold
  **Shift** to select or middle-click paste yourself. If the program has the mouse and Witty has
  no selection to copy, the Copy shortcut shows a reminder to hold Shift while dragging.
- **Ctrl+C and Ctrl+V** go to the program, as in any terminal, also with text selected in an
  [activity panel](agents.md#the-activity-panel)'s output. Copy is **Ctrl+Shift+C**; paste is **Ctrl+Shift+V** or
  **Shift+Insert**.

### Dropping files

Drop one or more files over a local terminal to paste their absolute paths. Witty quotes each path
for a shell, separates paths with spaces and uses one ordinary paste. You choose when to press
**Enter**. An agent or editor may show the quotes literally. Witty reads only the path, so a drop
doesn't upload the file or attach an image to a conversation. Even during broadcast, only
the pane under the pointer receives the paths.

Witty refuses a drop over a known remote session or outside a terminal grid. It allows a local
pane even if it can't identify the foreground program. If any path contains control characters,
line breaks or invalid UTF-8, the whole drop is rejected. On X11 the pointer must still be over
the pane when Witty receives the drop. Native Wayland windows currently receive no file drops
from the window toolkit.

## Scrolling

- **The wheel** scrolls the scrollback, three lines a notch. On the alternate screen (`less`, `man`, an editor) it
  sends arrow keys to the program instead. A program that asked for the mouse gets the wheel itself; outside the
  alternate screen, Shift+wheel still scrolls the scrollback. **Shift+PageUp** and **Shift+PageDown** scroll a page.
- **The wheel over the tab bar** selects the next tab a notch down and the previous tab a notch up, stopping at the
  first and last tab ([`[tabs] wheel_switches`](settings.md#tabs), on by default). **Shift+wheel** or a sideways
  scroll there scrolls the bar: a Scroll-style strip, or Wrap rows that overflow.
- **The scrollbar** sits in a thin lane at the right edge of each pane. It shows while you are scrolled back, while
  you scroll, and when the pointer is near the right edge, then fades out about a second later. The lane stays
  reserved even when there is no scrollback yet. On the alternate screen, the grid takes the lane's space and gains
  any whole columns that fit. The lane returns when the program switches back to the primary screen.
- **Drag the thumb** to scroll; **click the lane** above or below it to move a page. Only presses in the lane go to
  the scrollbar; everywhere else the pane takes them.
- **Typing** (a key, pasted text, or text you compose with an input method) returns a scrolled-back terminal to the live
  screen. So does typing into it from the Overview's preview, when the terminal is in this window.

## The menus

The menus are by noun.

- **File**: New Window, [Git Client](workspaces.md#git-tabs), File Browser, Command Palette, Settings (the [Settings dialog](settings.md#the-settings-dialog), shown with
  its shortcut Ctrl+Comma), Close Window, Quit and End Everything.
- **Edit**: Copy, Paste, Paste Raw, Select All, Find, Select Mode, Previous Prompt, Next Prompt, Previous Failed Command, Scroll Command to Top,
  Select Command Output, Copy Last Output, Quick Select, Font Bigger, Font Smaller, Font Reset, Save Font
  Size as Default, Witty Mode (checked while on).
- **Pane** includes Split Right, Split Down, Split with Profile, Resize Panes,
  [Zoom Pane, Focus Pane and Swap Pane](workspaces.md#zoom-and-swap-panes), Stack with, Float, Pin, Dock, Broadcast Input, Promote Pane to Tab
  (moves the pane into a new tab after its own), Move Pane to Workspace, Activity panel and Close Pane.
- **Tab**: New Tab, New Tab with Profile, Rename Tab, Close Tab, Close Other Tabs, Move Tab Left, Move Tab Right, Move
  Tab to New Window, Go to Tab (opens at the active tab and marks it), Reopen Last Closed, Recently Closed, Tab Position.
- **Workspace**: New Workspace, Save Layout, Open Layout, Rename Workspace, End Workspace, Switch to Workspace, Workspace Manager,
  Open Overview, Move Tab to Workspace, Scratch Terminal, Promote Scratch to Tab.
- **Help**: Keyboard Shortcuts (a dialog listing the shortcuts, with a row "Menu chords" for Ctrl or Alt plus a
  menu's letter, shown unless `chord_modifiers` is `[]`, and a row "In the Overview" for the Overview's keys; single
  window mode leaves out New Window and Move Tab to New Window), User Guides (opens these guides), About
  Witty.

Font Bigger and Font Smaller change the size in this window only. Save Font Size as Default writes it to
`font.size_px` in `config.toml`, and every window picks it up.

## Dialogs

- **Tab** moves between a dialog's buttons and fields, and **Space** or **Enter** presses the highlighted button.
  **Esc** cancels.
- **The close and end confirmations, Re-run, the paste question and the Claude Code hooks question have no default
  button.** Until you Tab to a button, Enter presses nothing in them, so a stray Enter never ends a program, runs a
  command, pastes or changes your agent settings. The first Tab (or Shift+Tab) lands on the safe button (Cancel, Not
  now, Just Reopen; Cancel in the paste question and in a restored terminal's held-command question), so Tab then
  Enter is harmless; Tab again to reach the others.
- **The Claude Code hooks question and a restored terminal's held-command question ignore keys and clicks for half a
  second after they appear**, and until the keys held then are released, since they can open while you are typing.
- In a **Rename** dialog, Enter in the name field renames.

## Default shortcuts

Every shortcut can be remapped with `[keys]` in `config.toml`; see below.

| Action | Shortcut |
|---|---|
| `new_tab` | Ctrl+Shift+T |
| `open_git` | Ctrl+Shift+G |
| `file_browser` | Ctrl+Shift+B |
| `new_workspace` | Ctrl+Shift+D |
| `workspace_manager` | Ctrl+Shift+E |
| `reopen_closed` | Ctrl+Shift+H |
| `new_window` | Ctrl+Shift+N |
| `close_pane` | Ctrl+Shift+W |
| `split_right` | Alt+Shift+Right |
| `split_down` | Alt+Shift+Down |
| `focus_left` / `focus_right` / `focus_up` / `focus_down` | Alt+Left / Right / Up / Down |
| `next_tab` | Ctrl+Tab |
| `prev_tab` | Ctrl+Shift+Tab |
| `copy` | Ctrl+Shift+C |
| `paste` | Ctrl+Shift+V |
| `scroll_page_up` | Shift+PageUp |
| `scroll_page_down` | Shift+PageDown |
| `font_bigger` | Ctrl+Plus |
| `font_smaller` | Ctrl+Minus |
| `font_reset` | Ctrl+0 |
| `select_all` | Ctrl+Shift+A |
| `find` | Ctrl+Shift+F |
| `select_mode` | Ctrl+Shift+M |
| `command_palette` | Ctrl+Shift+P |
| `open_settings` | Ctrl+Comma |
| `toggle_scratch` | F12 |
| `resize_mode` | Ctrl+Shift+R |
| `menu_mode` | none (unbound) |
| `toggle_witty_mode` | Ctrl+Shift+L |
| `go_to_tab_1` ... `go_to_tab_8` | Ctrl+Alt+1 ... Ctrl+Alt+8 |
| `go_to_last_tab` | Ctrl+Alt+9 |
| `move_tab_left` | Ctrl+Shift+Left |
| `move_tab_right` | Ctrl+Shift+Right |
| `toggle_activity_panel` | Ctrl+Shift+Y |
| `open_overview` | Ctrl+Shift+O |
| `agent_messages` | none (unbound) |

`move_tab_left` and `move_tab_right` take Ctrl+Shift+Left and Right from programs: nano and micro use them to select by
word. Bind the two actions to other chords under `[keys]` to give them back.

**Ctrl+Shift+1 ... Ctrl+Shift+9** open the first nine profiles in a new tab, in the order of the New Tab with Profile
list (with the built-in profiles, Ctrl+Shift+1 is Shell and Ctrl+Shift+2 is Claude Code here). A profile can have its
own shortcut instead (`shortcut` in `[[profiles]]`, see [settings](settings.md), or on its page in Settings > Profiles);
its place's chord is then free. A place whose chord another profile's shortcut or an action uses has none.

Ctrl+Shift+2 and Ctrl+Shift+6 are how a US keyboard types Ctrl+@ (NUL; Emacs's set-mark) and Ctrl+^ (Vim's
alternate file) in some terminals. While the second or sixth profile exists, Witty takes the chord; Ctrl+2 and Ctrl+6
still send those keys. To give a chord back to programs, give the profile in that place its own `shortcut`.

These actions have no shortcut until you bind one: `previous_prompt`, `next_prompt`, `previous_failed_command`,
`scroll_command_to_top`, `select_command_output`, `copy_last_output`, `quick_select`, `paste_raw` (paste with control characters kept),
`promote_scratch`, `stack_with`, `float_pane`, `pin_pane`, `dock_pane`, `broadcast_input`, `zoom_pane`, `swap_left`, `swap_right`, `swap_up`, `swap_down`, `promote_pane`, `move_tab_to_new_window`, `close_window`, `quit_all`, `resize_left`,
`resize_right`, `resize_up`, `resize_down`, `close_tab`, `rename_tab`,
`save_layout`, `open_layout`, `rename_workspace`, `end_workspace` (ends this window's workspace, after asking; see
[ending a workspace](workspaces.md#ending-a-workspace)), `show_shortcuts`, `open_user_guides`,
`show_tab_markers` (the Tab markers legend), `show_about`, `save_font_size`, `close_other_tabs`, `tab_style_wrap`,
`tab_style_scroll`, `tab_position_top`, `tab_position_bottom`.
(`resize_left` and the other three move the focused pane's edge; resize mode uses the arrows, Enter and Esc.)

## Input methods

Witty works with input methods such as fcitx5 and IBus, for Chinese, Japanese, Korean and other languages.

- While you compose, the text being composed (the preedit) shows in the terminal at the cursor, underlined. The part
  the input method is converting is shown inverted. The candidate window opens by the cursor.
- Only committed text is typed. Committing (usually Space or Enter) types the text into the terminal; Esc cancels and
  types nothing. The preedit is never part of a selection or the clipboard.
- While a preedit shows, key presses (Witty's shortcuts and menu chords included) go to the input method, not to Witty
  or the program.
- An input method sees every key first, so a shortcut of its own never reaches Witty, even with no preedit showing.
  IBus's Pinyin engine (ibus-libpinyin), for one, takes Ctrl+Shift+F (`find`) to switch between Simplified and
  Traditional Chinese. Remap the action under `[keys]` (see below), or change the input method's shortcut.
- Clicking in a terminal, or anything else that moves the keyboard to another terminal or field, cancels the
  composition.
- The search bar and the Overview's search box take input methods too: the preedit shows after the query, and committing
  types into the query.
- In the Overview, with the keys in the preview, the preedit shows in the preview at the previewed terminal's cursor
  (and in its pane, when this window shows that terminal), and committing types into the previewed terminal. Selecting
  another row, moving the keys out of the preview or closing the Overview cancels the composition.
- Input methods are off in terminals while a dialog, menu mode, resize mode, select mode, the search bar or the Overview
  is open, when no terminal is open, and while the window does not have focus. In the Overview they work only in its
  search box, its preview, and the tabs of its Messages and Manage pages, where committing starts a search.
  Text fields in dialogs and the palette take input methods as usual.

Set `ime = false` in the `[keyboard]` table of `config.toml` to turn input methods off in terminals, the search bar
and the Overview's search box, preview and tabs (see [settings](settings.md)). The setting applies at once.

## Programs that read keys precisely

A program can ask the terminal for exact key reports with the kitty keyboard protocol. With it, a program can tell
Shift+Enter from Enter, Ctrl+I from Tab, and a lone Esc from the start of an escape sequence, and it can see key
releases.

- Claude Code uses it so that Shift+Enter inserts a newline. Neovim and Helix use it for Esc, Ctrl+I and chords the
  old encoding cannot tell apart. Programs that do not ask see the same keys as before.
- It is on by default. A program turns it on itself; a well-behaved one turns it off when it exits. Witty's own
  shortcuts are matched first and never reach the program (except while a preedit shows: then the input method takes
  the key presses).
- Set `kitty_protocol = false` in the `[keyboard]` table to turn it off. Programs then see no support and use the old
  encoding. A change applies to terminals started after it; a running terminal keeps what it started with.

## Keypad and modifier keys

- On Wayland and X11, keypad keys reach programs as keypad keys. Super, Hyper, Meta, Caps Lock and Num Lock reach
  programs that use the kitty keyboard protocol as modifier bits. Super and Hyper chords arrive only where the desktop
  passes them to the window. Hyper is reported only when the layout puts it on a different modifier than Super, and
  Meta only when it is on a different modifier than Alt.
- In application keypad mode (a program sends `ESC =`) with Num Lock off, the keypad's operators and Enter send their
  application sequences: `+` sends `ESC O k`, Enter `ESC O M`, `*` `ESC O j`. The digit keys act as their Num Lock-off
  keys: arrows, Home, End, Page Up/Down, Insert, Delete, and keypad 5 as Begin (`ESC [ E`), as in xterm. Where the
  keymap has Shift turn them back into digits (`numpad:pc`, below), those send their application sequences (keypad 5:
  `ESC O 2 u`). With Num Lock on, the operators, Enter and the digits send plain text.
- With the kitty protocol's "report all keys" mode, every keypad key has its own code. Keypad 5 with Num Lock on sends
  `ESC [ 57404 ; 129 u`, where 129 is Num Lock's bit plus one.
- A main key and its keypad twin (the `5` on the number row and keypad 5) held together each keep their own press,
  repeats and release, in either order; only a press in the same instant as the other's repeat can swap names with
  that repeat, and each still types once. If Witty falls behind while you hold one, press the other, let both go and
  press either again, all in one instant, the program can see a `5` stay held until you press and release one of
  the two again. On X11 a window's keypad keys arrive as the main keys for a moment after it opens, until Witty's
  connection for them is ready.
- Mouse reports carry only Shift, Alt and Ctrl.
- Shortcuts match keypad keys as their main keys: Keypad Enter fires a binding on `enter`. Keypad keys cannot be bound
  on their own.
- A keypad key that acts as a navigation key fires only that key's shortcuts, never a digit's: with Num Lock off,
  Ctrl+Alt+Keypad 1 is Ctrl+Alt+End and does not go to tab 1. On Wayland and X11, keypad 5 with Num Lock off (Begin)
  fires no shortcut.
- On Wayland and X11, the keymap decides what Shift does to a keypad digit. In the default one of xkeyboard-config
  2.49, Shift changes nothing: Num Lock alone chooses between digits and navigation keys. With the XKB option
  `numpad:pc` (the classic behaviour), holding Shift swaps the two. So Ctrl+Shift+Keypad 4 is:

  | Keymap | Num Lock on | Num Lock off |
  |---|---|---|
  | Default | Ctrl+Shift+4: opens profile 4 | Ctrl+Shift+Left: moves the tab left |
  | `numpad:pc` | Ctrl+Shift+Left: moves the tab left | Ctrl+Shift+4: opens profile 4 |

  The other digits work the same way. With no profile of that number, the program gets the digit.
- On Windows and macOS, keypad keys still arrive as the main keys and the extra modifiers are not reported yet.

## Remapping

The Settings dialog's Shortcuts page lists every action with its shortcut and remaps them: click a chord and press the
new one, and a chord another action already has asks before it moves
([Settings](settings.md#the-settings-dialog)). In `config.toml`, `[keys]` remaps them:

```toml
[keys]
new_tab = "ctrl+shift+n"
close_tab = "ctrl+shift+q"
```

- A chord is modifiers and one key joined by `+`: `ctrl`, `shift`, `alt`, then a key. Case and modifier order do
  not matter.
- Keys: `a` to `z`, `0` to `9`, `f1` to `f12`, `plus`, `minus`, `comma`, `equals`, `tab`, `pageup`, `pagedown`, `home`,
  `end`, `insert`, `delete`, `left`, `right`, `up`, `down`, `space`, `enter`, `escape`,
  `backspace`. Write the plus key as `ctrl+plus`.
- `0` to `9` name a key by its place: the digit row (or keypad) key that types that digit on a US keyboard, whatever
  your layout prints on it. So `ctrl+shift+1` works where Shift+1 types `!`, and `ctrl+alt+6` where the key types `-`
  (AZERTY). A digit typed from another key still matches too. Letters follow your layout.
- A bare Ctrl+letter (such as `ctrl+c`) is refused: it belongs to the program in the terminal.
- A chord that would type needs Ctrl or Alt: letters, digits, `plus`, `minus`, `comma`, `equals`, `space`, `enter`,
  `tab`, `backspace`, `escape` and `delete` are refused alone or with Shift (`t`, `shift+a`, `shift+enter`). Function
  keys work alone (`f5`); with Shift, so do `pageup`, `pagedown`, `home`, `end`, `insert` and the arrows. This covers
  profile shortcuts too.
- `new_tab = "none"` removes that action's default chord (any case); the chord is then free for another action in the
  same file. A profile `shortcut` cannot be `"none"`: leave it out.
- A chord in `[keys]` or a profile's `shortcut` that is a menu chord (Ctrl or Alt plus a menu's letter, following
  `chord_modifiers`; for example `alt+t` while Alt is a chord modifier) clashes with the menu and is reported. Change
  `chord_modifiers` or pick another chord.
- Two actions, or an action and a profile shortcut, cannot share a chord. An unknown action is an error.
- `plus` also names the `=` key, so one key press can fire two different chords: `ctrl+plus` clashes with
  `ctrl+equals`, `ctrl+shift+equals` and `ctrl+shift+plus`, and `ctrl+shift+plus` with `ctrl+shift+equals` (the same
  with Alt).
- Every problem in `[keys]` is reported, each at its own line: an unknown action, a bad or refused chord and every
  clash. `[keys]` with an error keeps its earlier bindings (the defaults at start) and the rest of the file loads; the
  message names the file, line and column when it can.
