# Settings

Witty reads `~/.config/witty/config.toml` (or `$XDG_CONFIG_HOME/witty/config.toml`) and reloads it when it changes.
Every setting follows the file while Witty runs, with no restart. A few apply only to terminals started (or windows
opened) after the change, and opacity has a limit; each says so below.

Every setting is optional: a missing one takes its default. A missing file means all defaults. A wrong type or an
out-of-range value is an error that costs only its top-level key: a top-level setting, or a whole table such as
`[font]` or `[[profiles]]`. That key keeps the value in use (its default when Witty starts), and every other key
loads. An unknown key inside a table is an error that costs that table; an unknown top-level key is an error and
changes nothing. A file that is not TOML changes nothing at all: at start that means all defaults, and on a reload the
values in use stay.

Every error is reported with its line and column. Within one table, a value that does not parse shows only the first
such error, and it hides that table's range errors; when every value parses, the out-of-range values all show. `[keys]`
and `[[profiles]]` are checked together for a shortcut that clashes: while `[[profiles]]` has an error that leaves a
clashing shortcut, a valid `[keys]` is not applied either; while `[keys]` has an error, a profile shortcut that clashes
with the chord it keeps is the error. `default_profile` and `[[profiles]]` are tied the same way: while `[[profiles]]`
has an error, a `default_profile` that names a profile only the file's list had is the error, and it falls back too.
Each window shows a notice with the number of errors and the first one, and the settings dialog lists them all. The
server and the tray log each error; with no window showing a workspace the tray also notifies
([notifications](notifications-and-tray.md#when-configtoml-has-an-error)).

`config.toml` may be a symlink, for example into a dotfiles repository: Witty follows it and reloads when the file it
points to changes. When Witty writes the file itself (the Settings dialog's Save, Save Font Size as Default, Tab
Position and the other menu entries that save), it changes only those values and keeps the rest of the file as you wrote
it, comments included. A symlink stays a symlink, and the file it points to is written. A hard link does not survive:
the file is replaced by a new one. Witty refuses to write a file that is not TOML, or a change after which a top-level
table it touches has an error, or another table gets an error it did not have (a profile whose shortcut a `[keys]` edit
takes); text it does not touch, an error included, stays as you wrote it.

## The Settings dialog

Open it with File > Settings..., Ctrl+, or Open Settings in the command palette. Look-related changes preview in this
window as you make them: colours, fonts, cursor, opacity, pane dimming, tabs, the menu bar's position, Overview rows and
the activity panel. Other config file changes (workspace preferences, keyboard, notifications, tray and server settings) apply
at Save. Save writes the file and every window follows. The GPU applies at Save too, but only to windows opened after
it. Cancel or Escape puts this window back; with edits made, it asks "Discard changes?" first. In a text field, the
first Escape leaves the field (the search box also clears, and a number being typed is abandoned); the next one closes.

On Linux, **Workspaces › [Start Witty server at login](keep-terminals-running.md#start-at-desktop-login-on-linux)**
changes a separate desktop entry immediately. Cancel leaves that choice in place.

While it saves, Witty holds a hidden `.config.toml.witty-lock` beside the file so that two windows (or a window and the
tray) saving at once both land; the file stays afterwards and is safe to leave in place.

A dot marks a row you changed. A pill on a row says when it applies: "new terminals", "new windows" or "after
restart".

If `config.toml` changes while the dialog is open (you edit it by hand, or another window saves), the rows you have not
changed show the new values; your changed rows keep your edits. Save writes only the rows you changed, so it never
undoes another change to the file. Each window's dialog keeps its own edits.

The dialog edits every setting in this file.

The Shortcuts page lists every action under the menu that holds it (File, Edit, Pane, Tab, Workspace, Help, then Other
for the actions no menu holds), each with its shortcut, or None. The filter above the list keeps the actions whose name
contains its text, or whose shortcut has its keys, spelled as the page shows them or as `config.toml` does (`shift+pgup`
or `shift+pageup`): `ctrl+shift+t` finds Ctrl+Shift+T but not Ctrl+Shift+Tab, and the last key may be partly typed
(`ctrl+sh`). A row with no shortcut is found by what it shows (`none`). Last, the Profiles group shows each profile's
shortcut, greyed: its own, or Automatic with the Ctrl+Shift+N its place gives it (none free when that is taken). It is
part of the profile, edited on the profile's page in Settings > Profiles, not here. While `[keys]`, `[[profiles]]` or
`[menus]` has an error in the file, the page is read-only, and a line at its top says so beside an Open config.toml
button. If the error comes while the dialog is open, it undoes your unsaved shortcut and profile changes and any Menu
shortcut keys or Default profile change, each row saying why, so Save still writes your other changes. The dialog's
search finds the page by "shortcut", "key" or "binding".

To change a shortcut, click its chord: it reads `Press a key…`, and the next key you press, with its modifiers, is
recorded. While it records, every key is the row's: Tab, Enter, Ctrl+V and Alt+letter do nothing else. Escape stops
with no change and Backspace sets None; with a modifier held, each is a chord like any other. A chord `config.toml`
would refuse is not taken: the row says why, in the file's own words without the action and chord the row already
shows (a bare Ctrl+letter is the terminal program's, a key that types needs Ctrl or Alt, Alt+letter opens a menu while
`menus.chord_modifiers` has Alt), or `That key can't be a shortcut.`, and keeps recording for another try. A click
elsewhere, another page or the search ends recording. A chord another action or a profile already has asks first,
under the row: "Ctrl+Shift+W already does Close Pane. Use it here instead?" Replace gives it to this row and leaves
the other action with None, or the profile Automatic; Cancel changes nothing. Escape closes the question, like Cancel,
and the dialog stays open. A row whose shortcut is not its default shows ↺, which puts the default back (asking first,
the same way, when another has it now). If the file changes under the dialog and gives a chord you recorded to
another, your change is undone and its row says so. A chord you recorded is undone the same way if the file now makes
it a menu chord: the row says `config.toml now makes <Chord> a menu chord; your change was undone.` A Menu shortcut
keys change on the Keyboard page is undone if the file now has shortcuts it would make menu chords, and the row says
`config.toml now has shortcuts that would be menu chords; your change was undone.` Save writes one line per changed
action under `[keys]`: a shortcut set back to its default removes the line (None too, for an action unbound by
default), None writes `"none"`, and the rest of `[keys]`, comments included, is kept.

The Profiles page lists the profiles in the order the menus show them, each with its icon, name, command (or Your shell)
and shortcut, and a dot on a profile that is new, changed or moved. ↑ and ↓ move a profile, and with it the automatic
Ctrl+Shift+N shortcuts, which follow each place among the first nine. Duplicate puts a copy, `<name> copy` with no
shortcut of its own, below the profile; × deletes a profile at once, without asking (Cancel undoes it, as it undoes
every unsaved change), but never the last one; + Add profile adds `New profile` at the end and opens its page. Click a
profile's name or command to open its page; ‹ Profiles goes back, and so does picking another page or searching. While
the file has no `[[profiles]]`, the page shows `Shell` and the [installed agents and shells](#profiles).
Opening the page checks for new programs. Your first edit writes the whole list when you choose Save.
Renaming or deleting the default profile updates `default_profile` (deleting it leaves the first profile the default). While `[keys]`, `[[profiles]]` or
`[menus]` has an error in the file, the page and every profile's page are read-only, as is the Terminal page's Default
profile row, and a line at the top of the page says so beside an Open config.toml button; an error that comes while the
dialog is open undoes your profile changes, as for shortcuts. If the file changes while the dialog is open, a profile
you edited (matched by name) keeps your edit and the rest follow the file; if the file's change clashes with your edit,
the edit is undone and the list and the profile's page say so. If what is left of your changes is only moves and
deletions the new file cannot take (it removed every profile you kept), the whole list goes back to the file's, each
undone change noted, and a Default profile set to First profile (by you, or by deleting the default profile) goes back
to the file's too. A Default profile you picked that the file no longer has goes back to the file's, and the row says
so. The dialog's search finds the page by "profile" or "launch".

A profile's page edits its keys, a dot marking each field that differs from the file. Name, Icon (up to 4 characters,
shown in menus) and Command (the program and its arguments, quoted as a shell would; blank runs your shell) are text
fields. Starts in is This terminal's folder or A folder, with the folder's path under it (`~`, `~/…` or an absolute
path); picking A folder starts at `~`. Environment lists the profile's variables, a name and a value each: the file's in
name order, and the ones you add in the order you add them; × removes one, and + Add variable adds an empty row, which
shows the empty-name error at once, so Save waits until you name it or remove it. Shortcut shows the profile's own
shortcut, or Automatic with the Ctrl+Shift+N its place gives it (`Automatic (none free)` when that chord is taken or the
place is past the ninth). Click it to record a chord, as on the Shortcuts page: the next key you press, with its
modifiers, is the profile's; Backspace sets Automatic; Escape stops with no change. A chord the file would refuse shows
the file's reason under the field and keeps recording. A chord an action or another profile has asks first, under the
field: "Ctrl+Shift+T already does New Tab. Use it here instead?" Replace gives it to this profile and leaves the action
with None, or the other profile Automatic; Cancel changes nothing. The question and the reason take a space kept under
the field, so the fields below never move. Agent is None, an agent Witty knows (Claude Code or Codex), or an id Witty doesn't
list, shown as is and kept. A split starts is Automatic (the same profile when it runs your shell, else the default
profile), The same profile or The default profile; The same profile is not offered with an agent, nor an agent while a
split starts the same profile. Each field is checked as the file is: a text the file would refuse (a duplicate name, a
fifth icon character, a relative folder, an empty or repeated variable name) shows the file's own error message under
the field, and Save waits until you fix it. Save changes only the changed lines of an edited profile (removing its last
variable removes its `env`, a `[profiles.env]` table and its comments included). Adding profiles at the end of an otherwise
unchanged list keeps existing comments. Inserting, deleting or moving a profile rewrites the `[[profiles]]` tables
and loses comments inside them. The comment above the first table stays.

A text field with an error shows what is wrong under it. Save waits until you fix it, and Cancel or Escape asks
"Discard changes?" first (Escape in the field first leaves it).
When the file has errors, a banner at the top of the dialog lists the first ten, then "and N more", until a reload has
none. Save still works beside an error elsewhere in the file, and that text is kept as it is. It is refused only when
the file is not TOML, or when a table (or top-level setting) that the Save changes still has an error afterwards: fix that one in the file.

Open config.toml opens the file in a new tab that runs `$VISUAL`, else `$EDITOR`, through your login shell. With
neither set, the tab prints the path and stays at a shell. Limits: a non-interactive login shell reads `.zprofile` but
not `.zshrc`, so an `EDITOR` set only in `.zshrc` isn't seen; and only bash, zsh, sh and fish run as login shells, so
other shells don't read their login files. The dialog stays open, so close it (Cancel or Save) to type in a terminal
editor in the new tab.

Settings are in tables. Top-level keys come first in the file, before any `[table]`.

## Top level

| Setting | Default | Range |
|---|---|---|
| `scrollback_lines` | `10000` | 0 to 1,000,000; lines of history per terminal; applies to terminals started after a change |
| `grapheme_clustering` | `false` | `true` or `false`. Start with Unicode grapheme clustering (mode 2027). Applies to terminals started after a change. |
| `ui_font` | `"Inter"` | family for menus, tabs and dialogs, at most 128 bytes with no NUL. Empty or unavailable uses bundled Inter |
| `ui_font_size_px` | `13.5` | 10.0 to 24.0; text size of menus, tabs and dialogs, in logical pixels |
| `emoji_font` | `"Noto Color Emoji"` | a font family name, at most 128 bytes with no NUL; empty is the default |
| `shell` | none (your login shell) | a list: the program, then its arguments; the program must not be empty; up to 256 entries, each up to 4096 bytes with no NUL; applies to terminals started after a change |
| `default_profile` | none (the first profile) | the `name` of a configured or [built-in profile](#profiles) |
| `new_terminal` | `"tab"` | `tab` or `window`; where New Tab opens a terminal ([workspaces](workspaces.md#settings)) |

In the dialog, Shell is one line, split the way a shell splits it: spaces separate words, single and double quotes
group them, and outside quotes a backslash escapes the next character. Nothing expands: `~`, `$HOME` and `*` stay as
typed. A list from the file is shown joined back, with quotes around the words that need them. Blank uses your login
shell. When the dialog changes the list, it writes it on one line: a comment after the list stays, but comments
inside a multi-line list are lost.

Turn on **Settings → Terminal → Grapheme clustering** to join emoji sequences such as 👍🏽 and 👨‍👩‍👧.
Each takes two cells with clustering on. This also affects other Unicode text. Some shells and editors
count the characters separately and can misplace the cursor, so Witty leaves clustering off by default.
Programs can turn mode 2027 on or off. A full terminal reset restores the terminal’s starting preference.

Scrollback keeps what scrolls off the top of the screen. Text scrolled inside a region smaller than the screen
(a program that pins a status row, such as a status line under a pager) is not kept in scrollback. Narrowing a
terminal rewraps its scrollback into more rows; it keeps them, up to four times `scrollback_lines`, so widening back
restores the text, except what new output pushed out while the terminal was narrow.

## `[workspaces]`

| Setting | Default | Range |
|---|---|---|
| `window_mode` | `"switcher"` | Freeform (`switcher`) allows multiple workspaces in each window. Single window (`single`) shares one window. Window per workspace (`window`) gives each workspace its own [window](workspaces.md#window-modes). |
| `hide_single_switcher` | `false` | `true` hides the switcher when the window has only one workspace. |
| `auto_per_repo` | `false` | `true` or `false`; new tabs go to their repository's workspace ([auto workspace per repo](workspaces.md#auto-workspace-per-repo)) |

## `[font]`

| Setting | Default | Range |
|---|---|---|
| `family` | `"Monaspace Neon NF"` | terminal font family, at most 128 bytes with no NUL. Empty uses bundled Monaspace Neon with Nerd Font icons |
| `size_px` | `14.0` | 4.0 to 200.0 |
| `fallbacks` | `[]` | up to 16 family names, each 1 to 128 bytes with no NUL |
| `ligatures` | `false` | `true` or `false` |
| `features` | `[]` | up to 32 OpenType features, each `"cv01"` (on), `"-ss03"` (off) or `"cv01=2"` (0 to 999) |

Choose **Font** and **UI font** independently under **Settings → Appearance**. Both preview live.
The terminal ships with Monaspace Neon NF in regular, bold, italic and bold italic. Menus, tabs and dialogs
use Inter Regular and Medium. You can choose another installed family for either. Witty keeps Inter as a
fallback for missing UI glyphs.

**UI font size** scales the whole interface with its text: rows, icons and spacing too. Terminal text keeps its own
size. A dragged value applies when you release it.

In the file, put `ui_font` and `ui_font_size_px` before any table header.

```toml
ui_font = "DejaVu Sans"
ui_font_size_px = 15.0

[font]
family = "JetBrains Mono"
```

Clearing the terminal family restores Monaspace Neon NF. Only if the bundled font cannot load does Witty
try the desktop's monospace font, then fontconfig's monospace match, then Noto Sans Mono.

`fallbacks` are tried in order for a character the main family cannot draw, before the platform's own fallback. A family
that is not installed is skipped, with a warning in the log. In the dialog, Fallback fonts on the Appearance page lists
them in order: "+ Add font" offers the installed families, ↑ and ↓ reorder, × removes, and it holds at most 16. A name
that is not installed stays in the list as it is. When the dialog changes the list, it writes it on one line: a comment
after the list stays, but comments inside a multi-line list are lost.

`ligatures` joins runs of 2 to 16 punctuation characters with one style (`->`, `=>`, `!=`, `===`) into the font's
ligature glyph, if the font has one. For Monaspace Neon NF this enables its ten programming sets for these
runs. Letters and digits never join (`fi`, `www`, `0x`),
and a run with a wide character in it is drawn cell by cell. Selection, search tint and the cursor still work per
cell. With `false`, or a font without ligatures, text is drawn as before. It follows the file live, with no restart.

`features` turns OpenType features of the main font on or off, such as a slashed zero. Each font gives its `cv` and `ss`
tags its own meanings, so they never apply to `fallbacks`, and you may need to change them when you change the font. A
tag the font lacks does nothing. In the dialog, type them with spaces between. Monaspace Neon NF has `cv01` (four other
zeros), `cv02` (a `1` without a base), `cv10` and `cv11` (`l i` and `f j r t`), `cv30` and `cv31` (asterisks), and
`ss01` to `ss10`, its ligature sets. Witty turns those ten on with `ligatures`; `-ss03` turns off the arrows.
Witty draws letters one cell at a time, so features that depend on neighbouring letters, such as Monaspace's texture
healing, have no effect.

```toml
[font]
features = ["cv01=2", "-ss03"]
```

Font Bigger, Font Smaller and Font Reset change one window only. Edit > Save Font Size as Default writes
`font.size_px` and all windows follow.

## `[colors]`

| Setting | Default | Range |
|---|---|---|
| `scheme` | `"crisp-dark"` | a name from [Color schemes](#color-schemes) |
| `minimum_contrast` | `1.0` | 1.0 to 21.0; the least contrast ratio between text and its background. 1.0 is off |

`minimum_contrast` lightens or darkens text that is too close to its background, only as far as needed. It uses the
[WCAG contrast ratio](https://www.w3.org/TR/WCAG22/#dfn-contrast-ratio), where 4.5 suits most text and 7 is strong. It
includes dim and selected text. Box drawing, block and Powerline shapes, emoji and images keep their colors. Text that
a program hides by giving it the background's color shows. Dimming of unfocused panes and a translucent window come
after it, so text there can fall below the ratio.

The settings file rejects individual `foreground`, `background`, `cursor`, `selection` and `palette` keys.

Programs can change the palette, text, background and cursor colors in their own terminal.
A reset restores the current scheme. Witty also displays single, double, curly, dotted
and dashed underlines in the color the program requests.

### Color schemes

| Family | Dark | Light |
|---|---|---|
| Crisp | `crisp-dark` | `crisp-light` |
| Witty | `witty-dark` | |
| [Ayu](https://github.com/ayu-theme/vscode-ayu) | `ayu-dark`, `ayu-mirage` | `ayu-light` |
| [Catppuccin](https://github.com/catppuccin/catppuccin) | `catppuccin-frappe`, `catppuccin-macchiato`, `catppuccin-mocha` | `catppuccin-latte` |
| [Dracula](https://draculatheme.com) | `dracula` | |
| [Everforest](https://github.com/sainnhe/everforest) | `everforest-dark` | `everforest-light` |
| [GitHub](https://github.com/projekt0n/github-nvim-theme) | `github-dark` | `github-light` |
| [Gruvbox](https://github.com/morhetz/gruvbox) | `gruvbox-dark` | `gruvbox-light` |
| [Kanagawa](https://github.com/rebelot/kanagawa.nvim) | `kanagawa-wave` | `kanagawa-lotus` |
| [Monokai](https://github.com/microsoft/vscode) | `monokai` | |
| [Night Owl](https://github.com/sdras/night-owl-vscode-theme) | `night-owl` | |
| [Nord](https://www.nordtheme.com) | `nord` | |
| One, [dark](https://github.com/joshdick/onedark.vim) and [light](https://github.com/atom/one-light-syntax) | `one-dark` | `one-light` |
| [Rosé Pine](https://rosepinetheme.com) | `rose-pine`, `rose-pine-moon` | `rose-pine-dawn` |
| [Solarized](https://ethanschoonover.com/solarized/) | `solarized-dark` | `solarized-light` |
| [Tokyo Night](https://github.com/folke/tokyonight.nvim) | `tokyo-night`, `tokyo-night-storm`, `tokyo-night-moon` | `tokyo-night-day` |

## `[tabs]`

| Setting | Default | Range |
|---|---|---|
| `style` | `"wrap"` | `wrap` (tabs wrap onto more rows) or `scroll` |
| `position` | `"top"` | `top` or `bottom` (no vertical tabs yet) |
| `max_width_px` | `525.0` | 119.0 to 1200.0; preferred maximum width in points, including padding, markers, text and the close button. A longer title ends in "…" |
| `wheel_switches` | `true` | `true` or `false`; the wheel over the tab bar selects the next or previous tab, stopping at the ends; Shift+wheel or a sideways scroll scrolls the bar |
| `show_agent_icons` | `true` | `true` or `false`. Show the first pane’s agent icon before the title when the adapter supplies one. |
| `show_agent_branches` | `false` | `true` or `false`. Show the Git branch on tabs whose first pane runs an agent. |
| `repo_marker` | `"dot"` | `dot` or `underline` |

The Tab menu's Tab Position entries write `position`; `style` is in Settings > Tabs & Windows and in the command
palette (Tab Style: Wrap, Tab Style: Scroll).

At the default `max_width_px` of 525 points, the padding, status slot, repo dot and close button take 77 points.
That leaves 448 points for the title and branch label. An agent icon takes 12 of those points when shown.
At the minimum width of 119 points the title takes priority over the branch label. In `scroll` this
setting caps the tab width. In `wrap`, tabs can shrink by up to 15% to keep everything on one line. When tabs
wrap, each row except the last can grow beyond the setting to fill the bar. Clipped text gets the extra room first.

`repo_marker` picks how a tab in a git repo shows it, in the repo's colour: `dot` draws a small dot just before the
tab's close button, `underline` draws a line along the inside of the tab's bottom edge. A tab outside a repo draws no
marker.

With many tabs, `wrap` takes at most a third of the window's height and scrolls beyond that, so the panes always keep
some height. `scroll` brings the active tab into view when it changes (scrolling away without changing tab is left
alone). In both, the New button stays outside the scrolling part.

## `[cursor]`

| Setting | Default | Range |
|---|---|---|
| `style` | `"block"` | `block`, `beam` or `underline` |

This is the shape until the program in the terminal chooses its own (vim's beam in insert mode wins). There is no
blinking cursor: blinking would wake every window twice a second, and Witty keeps an idle window from using the CPU.

## `[window]`

| Setting | Default | Range |
|---|---|---|
| `opacity` | `1.0` | 0.1 to 1.0 |

`opacity` applies only to the terminal's default background. Cells with their own background and the chrome stay
opaque. Transparency requires a compositor. If Witty detects that the display has no compositor when a window opens,
it draws the default background at 1.0 for the life of that window, even if `opacity` is below 1.0.

A window opened at 1.0 also stays opaque. To use a lower value, open a new window after changing the setting.
A window opened with transparency follows later changes immediately.

## `[gpu]`

| Setting | Default | Range |
|---|---|---|
| `power_preference` | `"low"` | `low` (the low-power GPU, usually the integrated one), `high` (the high-performance GPU, usually the discrete one) or `none` (no preference: the first GPU wgpu finds, which can be a software renderer); applies to windows opened after a change |

On a machine with more than one GPU, this picks the one a window renders on. Each window chooses when it opens, so an
open window keeps its GPU. `low` saves power on a laptop. Choose `high` when the monitor is plugged into the discrete
card, as on many desktops, where drawing on the integrated GPU costs a copy between cards. On a machine with one GPU,
`low` and `high` make no difference. `none` does not rank the GPUs at all: the window takes the first one wgpu finds,
which can be a software renderer (such as lavapipe) and much slower.

Each window also reads the environment variable `WGPU_POWER_PREF` (`low`, `high` or `none`) from its own environment,
and when it is set it overrides the setting, for example `WGPU_POWER_PREF=high witty`. Windows the tray opens (the
Overview, or a workspace opened from the tray) inherit the environment of the launch that started the server, so a
`WGPU_POWER_PREF` on that launch reaches them too, for as long as that server runs. Any other value is ignored, with a
warning in the log, and the setting applies. With `WITTY_LOG=info`, each window logs the GPU it got, the preference
and where the preference came from.

## `[panes]`

| Setting | Default | Range |
|---|---|---|
| `unfocused_dim` | `0.2` | 0.0 to 0.75; how far panes without the keyboard fade toward the background, 0.0 is off |
| `mark_failed_commands` | `true` | `true` or `false`; a red bar beside each [command that failed](shell-integration.md#failed-commands). Applies at once |

With more than one pane shown (a split, or the scratch terminal over a tab), the panes that do not have the keyboard
are dimmed and their cursor is drawn as a hollow box; the pane you type in is drawn as is. The background itself does
not change, so only text and coloured cells fade. The lines between split panes stay: they are the handles you drag
to resize.

## `[menus]`

| Setting | Default | Range |
|---|---|---|
| `alt_tap` | `true` | `true` or `false`; a lone Alt tap enters menu mode |
| `chord_modifiers` | `["ctrl", "alt"]` | `["ctrl", "alt"]`, `["ctrl"]`, `["alt"]` or `[]`; Ctrl or Alt plus a menu letter opens that menu; Settings > Keyboard > Menu shortcut keys, which asks before clearing shortcuts it would make menu chords ([keyboard](keyboard.md#settings)) |
| `hints` | `"always"` | `"always"` or `"never"`; `never`: menu letters show only in menus opened from the keyboard and in the bar while menu mode is on |
| `position` | `"top"` | `"top"` or `"bottom"`; at the bottom the menu bar is the window's bottom strip and menus open upward |

See [keyboard](keyboard.md).

## `[keyboard]`

| Setting | Default | Range |
|---|---|---|
| `kitty_protocol` | `true` | `true` or `false`; programs may use the kitty keyboard protocol. Applies to terminals started after a change. Off: programs see a terminal without the protocol and get the old key encoding |
| `ime` | `true` | `true` or `false`; applied at once. Off: no input method composes in terminals, the search bar or the Overview's search box, preview and tabs (text fields in dialogs and the palette still do) |

A running terminal keeps the `kitty_protocol` it started with. See [keyboard](keyboard.md).

## `[selection]`

| Setting | Default | Range |
|---|---|---|
| `word_chars` | `":@-./_~?&=%+#"` | up to 256 bytes; the characters besides letters and digits that belong to a word |
| `quick_select_patterns` | `[]` | up to 8 regular expressions of at most 256 bytes each |

Add copy-only labels to [Quick Select](keyboard.md#shell-commands-and-quick-select) for text
such as issue numbers. Built-in matches take priority. In Settings, enter each expression in
single quotes with a space between expressions. In the file, use a TOML list.

```toml
[selection]
quick_select_patterns = ['TASK-[0-9]+', 'INC[0-9]{6}']
```

Expressions that can match empty text or exceed the compiler's size limits are rejected.
Matches are case sensitive unless the expression specifies otherwise. Type the label to
copy its displayed text. Holding Shift shows a reminder that the match can only be copied.

A double click selects the run of word characters under the pointer, so with the default it takes a whole URL with
its query string, a path, `user@host:path` or `--flag=value`. One trailing `.`, `:` or `,` is left out (the end of a
sentence), unless you double-clicked on it. Select mode's word moves (Ctrl+Left and Ctrl+Right) use the same set.
An empty string makes words letters and digits only.

## `[paste]`

| Setting | Default | Range |
|---|---|---|
| `confirm_line_breaks` | `true` | `true` or `false`; ask before a multi-line paste into a program that has not turned on bracketed paste |
| `confirm_over_kib` | `64` | 0 to 10,240; ask before a paste over this many KiB, and 0 turns the check off |
| `trim_final_line_break` | `true` | `true` or `false`; a text that ends in exactly one line break and holds no other pastes without it |

The window asks before it pastes when the text has a line break and the program has not turned on bracketed paste
(each line could run as a command), or when the text is over `confirm_over_kib`. Paste Raw also asks when the text
holds control characters, and says which. The questions are only asked of what you paste, never of what a program
does.

## `[clipboard]`

| Setting | Default | Range |
|---|---|---|
| `program_writes` | `"allow"` | `"allow"`, `"ask"` or `"deny"`; whether a program in the focused terminal can replace or clear the clipboard |

Programs that handle the mouse themselves, such as Claude Code, tmux and vim, copy by asking the terminal to
set the clipboard (OSC 52). This also works over SSH. With `"allow"` the text goes straight to the clipboard, so
any program in the focused terminal, a remote one included, can change what you paste next. If `config.toml` or this
section can't be read when the server starts, Witty asks until it can.

With `"ask"`, a dialog shows the terminal name and byte count. Choose **Allow once** for that one request or
**Deny** to keep your clipboard unchanged. Changing focus or waiting 15 seconds denies the request. A program can
set its own title, so check which terminal is asking.

With any choice, Witty ignores a request from a terminal that isn't focused and never sends your clipboard
contents to a program in response to OSC 52. It accepts up to 1 MiB of UTF-8 text, and an empty value clears the
clipboard. Invalid base64, embedded NULs, larger values and requests for the primary selection are ignored. The
`[paste]` questions above apply only when you paste into the terminal.

## `[shell_integration]`

| Setting | Default | Range |
|---|---|---|
| `enabled` | `true` | `true` or `false`; applies to shells started after a change |

See [shell integration](shell-integration.md).

## `[status]`

| Setting | Default | Range |
|---|---|---|
| `long_running_secs` | `10` | 1 to 86,400; a foreground command running this long counts as Working, and so does this much steady output at a [remote](agents.md#at-a-remote-prompt) or [database](agents.md#at-a-database-prompt) prompt |
| `quiet_after_secs` | `30` | 1 to 86,400; silence this long after busy output is Gone quiet |
| `busy_min_secs` | `2` | 1 to 86,400; output must have flowed this long before silence counts |

A change to `[status]` applies at once, to every terminal, including a command already running.

## `[activity_panel]`

| Setting | Default | Range |
|---|---|---|
| `side` | `"right"` | `left` or `right` of the terminal |
| `width_px` | `360.0` | 160.0 to 1200.0, or drag the panel's edge |
| `open_for_agents` | `false` | `true` or `false` for agents that use the default |
| `claude_code` | `"inherit"` | `"inherit"`, `"open"` or `"closed"` for Claude Code |
| `codex` | `"closed"` | `"inherit"`, `"open"` or `"closed"` for Codex |
| `antigravity` | `"inherit"` | `"inherit"`, `"open"` or `"closed"` for Antigravity (`agy`) |

In **Settings → Agents**, choose **Use default** (`"inherit"`) to follow **Open activity by default**
(`open_for_agents`). **Open** shows the panel from the agent's first command when the pane has room.
**Closed** keeps the commands available from the menu bar.

Click **N commands** or press **Ctrl+Shift+Y** to save **Open** or **Closed** for that agent across
windows. Other agents without a separate setting share `open_for_agents`. A shell or a pane with a
saved layout choice keeps its own toggle in this window. See [Activity panel](agents.md#the-activity-panel).

## `[overview]`

| Setting | Default | Range |
|---|---|---|
| `rows` | `"auto"` | `auto`, `one-line` or `two-line`; auto gives each row one line when the list is about 520 pt wide or more, else two |

## `[links]`

| Setting | Default | Range |
|---|---|---|
| `open_image_file_previews` | `true` | Ctrl+click opens PNG and JPEG files in the [image preview](links.md#preview-an-image). Set to `false` for the desktop viewer. Applies at once. |
| `open_text_file_previews` | `true` | `true` or `false`. Ctrl+click opens a [side preview](links.md#preview-text) when enabled, or the editor when disabled. Applies at once. |
| `editor` | `"auto"` | `auto` or a command template for the editor. Applies at once. |
| `editor_in_tab` | `false` | `true` or `false`; with a template, `true` runs it in a new tab even when Witty doesn't know its program as a terminal editor; no effect with `auto`; applies at once |

With `auto`, Witty tries these in order: `$VISUAL`, then `$EDITOR`, then the desktop's default text editor (found
with `xdg-mime`, and used only if Witty knows how to open that editor at a line), then the desktop opener with the
file only, which loses the line. It never falls back to vi. Witty reads `$VISUAL` and `$EDITOR` from its own
environment; when it has neither (a window started from the desktop often hasn't run your shell's startup files), it
asks your login shell once, in the background, and uses what its startup files set (zsh reads `~/.zshrc`, fish
`config.fish`, and bash its profile, which usually reads `~/.bashrc`). A shell that takes more than 3 seconds to
start gives no answer.

A template is a command line such as `"nvim +{line} {file}"` or `"code -g {file}:{line}:{col}"`. `{file}` is the path,
`{line}` the line number and `{col}` the column; each is 1 when the link gives none. The program (the first word)
can't be a placeholder.

`{file}` must be a word of its own, in one of these forms: `{file}`, `{file}:{line}`, `{file}:{line}:{col}`,
`--option={file}` (also with `:{line}:{col}`), or `file://{file}`, alone or as an option's value
(`--file-uri=file://{file}`). A template with no `{file}`, or with `{file}` anywhere else, is refused: a path from
terminal output inside a larger word, as in `nvim -c "e {file}"`, `vim +e{file}` or `python -c 'open("{file}")'`, can
be read by the program as code, and a file name may hold what the program runs. The refusal names the word and the
reason, in the settings notice at startup and under the field in the settings dialog. To use such a program, put the
command in a script that takes the path as its argument, and give the script `{file}`: `"my-open {file}"`.

A shell running a command string (`sh -c "nvim {file}"`, `bash -lc …`) is refused too, since the path would be read as
shell code; so is one behind a wrapper (`env sh -c …`, `sudo bash -lc …`, `env -S "sh -c …"`): a shell word anywhere,
followed later by an option holding `c` or `C`. Quotes and backslashes inside a word don't hide a shell
(`env -S "'sh'" -c {file}`), and `+c`, `+lc` and the like count as such an option. That also refuses
`tool --lang sh --color {file}`, and `nvim -c "set nu" -c e {file}`, since `nu` is a shell too; write `set number`.

A word also counts as a shell word when the last part of its path comes from a `${…}`: `${SHELL}`, or `${X:/bin/sh}`
with its default value. `${HOME}/bin/nvim` doesn't count. Beside `env`, a `$` in the last part of the path counts as
well, since `env -S` expands a bare `$SHELL` in some versions (uutils coreutils 0.0.27 through 0.9.0, read in its
source); `nvim -c 'cd $HOME' -c e {file}` is fine.

After a possible shell name, Witty treats any later word containing `${` as a possible command option such as
`-c`. With `env` or `uu-env`, a bare `$` also counts. Witty checks the template without reading the variables.
It refuses both `env -S 'bash ${O}' {file}` and `env -S '${EDITOR} ${ARGS}' {file}`. Use a script that takes
`{file}` as an argument, or name the editor directly, as in `env -S 'nvim ${ARGS}' {file}`.

Witty can't tell when a program runs or evaluates an argument of its own (`watch`, `ssh`, `python -c {file}`,
`env --split-string={file}`), so don't give it `{file}`.

A terminal editor opens in a new tab, in the folder of the terminal you clicked. A GUI editor starts on its own. A
template whose program Witty doesn't know runs as a GUI editor, unless `editor_in_tab` is `true`: then every template
runs in a tab. In the settings dialog that is **Editor runs in a tab**, on the Terminal page.

With `auto`, a `$VISUAL` or `$EDITOR` whose program Witty doesn't know opens in a tab with the file only (no line),
since those variables usually name terminal editors. emacs starts as a GUI editor, but with `-nw`, `-t`,
`--no-window-system` or `--tty` among its arguments it opens in a tab. In the settings dialog, `editor` is **Open files
in** on the Terminal page: blank or `auto` is automatic. See [Links](links.md) for what opens where.

## `[agent_messages]`

| Setting | Default | Range |
|---|---|---|
| `pause_after` | `6` | 1 to 50; after this many messages between two agents without you, Witty asks you before the next one |

A change applies at once. The count between two agents starts again when you press Enter in either agent's terminal or
let them go on. In the settings dialog it is **Ask after this many messages**, on the Agents page.

## `[notifications]` and `[tray]`

| Setting | Default | Range |
|---|---|---|
| `notifications.enabled` | `true` | master switch |
| `notifications.when` | `"unfocused"` | `unfocused` (no Witty window has focus) or `always` |
| `notifications.needs_you`, `failed`, `done`, `program` | `true` | `true` or `false` |
| `notifications.gone_quiet`, `working`, `new_output` | `false` | `true` or `false` |
| `tray.enabled` | `true` | `true` or `false`; applies at once |

See [The Overview, notifications and the tray](notifications-and-tray.md).

## `[keys]`

Maps an action name to a chord, such as `new_tab = "ctrl+shift+t"`. Settings > Shortcuts edits it: click a chord and
press the new one. Defaults, actions and chord syntax are in [keyboard](keyboard.md). Empty by default.
`toggle_witty_mode` is `ctrl+shift+l` unless you rebind it; `menu_mode` has no chord until you bind one.

## `[[profiles]]`

The server checks for programs when it starts and when you open Settings > Profiles.
Without a profile list in `config.toml`, the menu starts with `Shell`, followed by installed agents
(such as `Claude Code here` and `Codex here`), then other installed shells. Witty writes nothing for this list.
A launch that needs a named built-in, including one selected by `default_profile`, waits up to six seconds
for the server to connect and report its scan. If that fails, the usual missing-profile fallback applies.

On Unix, Witty looks in `/etc/shells` for Bash, Zsh, Fish, Nushell, PowerShell, Elvish, Xonsh, tcsh and ksh, in that
order. It skips the default shell and duplicate paths, including symbolic links. It checks your interactive
login shell’s PATH for agents, `nu` and `pwsh`. On macOS it also checks `/opt/homebrew/bin` and `/usr/local/bin`
for shells. If the login shell fails or takes longer than five seconds, Witty logs a warning and uses only
`/etc/shells`.

Agent profiles run a command by name. If an agent appears in the menu but fails to start, check that a
non-interactive login shell can find it. For example, Zsh reads `~/.zshrc` during discovery and skips it
when launching a command. Put the PATH change in `~/.zprofile` or give the profile an absolute command path.

With your own list, Witty adds new programs at the end and shows a notice such as “Added profiles: Codex here, Zsh”.
Your existing Ctrl+Shift+N shortcuts stay in place. A profile with the same `agent` or the same shell executable
already counts, even under another name. If a different profile has the same name, Witty adds a number such as `(2)`.
Witty skips the update if the profile list has an error.

Witty remembers programs it added or found in your list in `$XDG_STATE_HOME/witty/discovered-profiles.json`
(default `~/.local/state/witty/discovered-profiles.json`). Once recorded, a profile you delete stays deleted.
To offer all programs again, delete that file and reopen Settings > Profiles.

A configured list must contain at least one profile. Each profile accepts these keys.

| Key | Default | Range |
|---|---|---|
| `name` | required | 1 to 64 characters, unique |
| `command` | none (your shell) | program then arguments; the program must not be empty; up to 256 arguments, each up to 4096 bytes |
| `cwd` | `"current"` | `"current"` (the focused terminal's folder), `"~"`, `"~/..."` or an absolute path |
| `env` | `{}` | up to 256 variables; names non-empty with no `=` |
| `icon` | none | at most 4 characters |
| `shortcut` | Ctrl+Shift+N for the Nth of the first nine profiles | a chord; must not clash with another profile, an action or a menu chord |
| `schemes` | none | two named color schemes in light, dark order |
| `agent` | none | `[a-z0-9_-]`, 1 to 64 characters |
| `split` | none: `"duplicate"` for a shell profile (no `command`, no `agent`), else `"default"` | `"duplicate"` (this profile again) or `"default"` (the default profile); not `"duplicate"` with an `agent` |

To follow the desktop for one profile, add `schemes = ["crisp-light", "crisp-dark"]` to its
`[[profiles]]` table in `config.toml`. Use any two names from the Colors table above. Witty uses
the first for a light desktop and the second for dark. On Linux the focused window reports
the desktop preference from the settings portal. If no preference is available, or you leave
out `schemes`, the terminal uses your usual `[colors]` scheme. All windows share the same
terminal colors. A program can override colors in its terminal until it resets them.

```toml
[[profiles]]
name = "Shell"
icon = ">_"

[[profiles]]
name = "Notes"
command = ["nvim", "notes.md"]
cwd = "~/notes"
shortcut = "ctrl+shift+k"
```
