# Tabs, the menu bar, and every setting in Settings: design

Date: 2026-12-13. Status: approved by the owner in brainstorming; mockups in the brainstorm companion (`menu-bottom`,
`shortcuts`, `profiles`, `small-editors`).

## Why

The owner's feedback round of 2026-12-13, after the settings dialog shipped:

1. Tab Style can come off the menu now that Settings has it.
2. The user picks whether the menu bar sits at the top or the bottom.
3. The user sets the tab's maximum width.
4. Recently closed sessions belong in the Overview's group-by-status view, not the group-by-workspace view.
5. Every config option is in Settings.
6. The mouse wheel, optionally, switches tabs.
7. Bug: typing `exit` in the last tab of a workspace closed the window, though other workspaces were open and the window
   was in single window mode. Without single window mode too, a window that switches between workspaces should stay
   open while it has another to show.

The aim: the settings dialog becomes the whole surface for configuring Jetty, so `config.toml` is optional for
everyone; and a window that switches between workspaces behaves like one, whatever way a workspace ends.

## Goals

- Each of the seven items, as decided below.
- After this work, the dialog's foot notes that point to `config.toml` for something it cannot edit are gone: no key in
  `docs/user/settings.md` is file-only.

## Non-goals

- More than one chord per action. `[keys]` maps an action to one chord (or `none`) today, and stays so.
- Editing colour schemes beyond picking one (the colour override keys were removed; `colors.scheme` is in the dialog).
- Changing what End Workspace, Quit, or a window in plain window mode do.

## Anti-goals

- A shortcut or profile edit that leaves the file with a clash, or a Save that fails on one the dialog let you make.
- Losing a user's hand-written `config.toml` text that the edit did not touch (the dialog's existing rule).
- Anything that moves or reflows when a key is pressed (the owner's UI rule).

## Constraints

- Standards §1: `jetty-core` stays pure and knows nothing of window modes; `jetty-config` has no GUI.
- The settings catalogue (`crates/jetty-config/src/schema/catalogue.rs`) is the one list of single-value settings; its
  tests tie each entry to the loader and to `docs/user/settings.md`.
- The dialog saves only the keys you changed and keeps the rest of the file as written (`docs/user/settings.md`, "The
  Settings dialog").
- UI taste: roomy, Inter, bordered controls, no lines between areas, quiet fills.

## Approaches

Only item 7 had a real choice of how to build it.

- **Chosen: the core reports, the router decides.** Every way a workspace runs out of tabs (a terminal exits, the last
  tab or pane closes, the last tab moves to another workspace) goes through one function in `jetty-core`,
  `Model::retire_if_empty` (`crates/jetty-core/src/lifecycle.rs`). It emits `Effect::CloseWindow` today, whatever the
  window's mode. It will report that the workspace ended in window W, and the server's router, which knows each
  window's mode, decides: switch, or close.
- Rejected: teach `jetty-core` window modes. Works, but pulls a client preference into the pure core (standards §1).
- Rejected: switch the window before each command that might end a workspace, as End Workspace does today
  (`crates/jetty-server/src/router/end_workspace.rs`). That is the pattern that missed `exit`; it has to be repeated
  on every path.

The rest follows patterns the code has: new catalogue entries for single values, custom-drawn pages for lists (as the
Profiles page is today), and the tab bar's existing top/bottom placement for the menu bar.

## The design

### 1. Tab Style leaves the Tab menu

- The Tab menu loses its Tab Style submenu (`crates/jetty-ui/src/menus/layout.rs`). Tab Position stays.
- `tabs.style` stays in Settings > Tabs & Windows. The `tab_style_wrap` and `tab_style_scroll` actions stay (unbound
  by default; in the command palette).
- `docs/user/settings.md` stops naming Tab Style among the menu entries that save.

### 2. Menu bar position

- New setting `menus.position`: `"top"` (default) or `"bottom"`. Settings > Tabs & Windows, row "Menu bar position",
  Top / Bottom. Applies now, and previews in the dialog like the other look settings.
- At the bottom, the menu bar is the window's outermost strip. With the tab bar also at the bottom, the tab bar sits
  between the terminal and the menu bar (owner's pick A); with the tab bar at the top, nothing else moves.
- At the bottom, a menu opens upward: its bottom edge on the bar, its items in their usual order, so the last item is
  nearest the bar. A submenu opens beside its entry, aligned so it stays on screen. Keyboard menu mode, letter hints
  and menu chords behave as at the top.
- The builder checks the tab bar's own drop-downs (workspace switcher, + New) with the tab bar at the bottom, since
  they share the problem; fixing them is in scope if they open off-screen.

### 3. Longest tab

- New setting `tabs.max_width_px`: the widest a tab may be, in points (the unit `activity_panel.width_px` uses), the
  whole tab: padding, markers and title. A longer title is cut with "…" as today. Settings > Tabs & Windows, row
  "Longest tab", a slider with a number. Applies now; previews.
- The default keeps today's widest tab: the 448-point title cap (`TITLE_MAX_W`) plus the tab's fixed parts
  (`tab_width` in `crates/jetty-ui/src/tabs/cache.rs`). The builder works out the number and writes it in the docs.
- Range: my call, 96 to 1200 points; the low end still shows the markers and a few characters.

### 4. Recently closed moves to group by status

- The Overview's Recently closed section shows only when grouping by status, after Quiet, folded as it is today. It
  leaves the group-by-workspace view.
- Search, the fold, keyboard selection and Reopen work as they do now. The status view has no state filter (the Show
  menu is in the workspace view only), so the section always shows there; my call.
- The Tab menu's Recently Closed list and Reopen Closed are unchanged.

### 5. Every option in Settings

The dialog gains editors for the six things that only the file could set. Each applies as the file's key does today
(the pills say when). The foot notes pointing to `config.toml` for them go.

**Small editors** (owner saw them in `small-editors`):

- **Fallback fonts** (`font.fallbacks`), Appearance: an ordered list; "+ Add font" opens the system font picker the
  Font row uses; each entry has move up, move down, remove. Capped at `MAX_FONT_FALLBACKS` (the add control disables
  at the cap).
- **Shell** (`shell`), Terminal: one text field holding the program and arguments. Blank removes the key, so the login
  shell runs; the placeholder names it.
- **Open files in** (`links.editor`), Terminal: a text field. Blank or "auto" means automatic and shows the placeholder
  "Automatic"; otherwise a command template with `{file}`, `{line}`, `{col}`, checked as the loader checks it, with
  the loader's message under the field while it is invalid.
- **Menu shortcut keys** (`menus.chord_modifiers`), Keyboard: a Ctrl and an Alt checkbox; neither turns the chords off.
  Ticking one can make an existing binding or profile shortcut a menu chord (Ctrl+T while `new_tab = "ctrl+t"`), which
  the loader refuses. So ticking asks first, like a recorded clash: "Ctrl+T, Ctrl+W are used by New Tab, … Clear
  them?" with Clear (those bindings become None, those profile shortcuts Automatic) and Cancel. My call; it needs the
  Shortcuts page's clash logic, so this row ships with plan 4, not plan 3.

Text fields that hold a command (Shell, a profile's Command) are one line, split into words the way a shell splits
them: spaces separate, single and double quotes group, backslash escapes. Showing a stored list joins it back, quoting
words that need it, so a list survives a round trip unchanged. My call: a small split/join pair in `jetty-config`
with its own tests, no new dependency.

**Shortcuts page** (owner's pick A in `shortcuts`):

- A new page, Shortcuts, between Keyboard and Profiles (`Category` gains it).
- Every action in `Action::ALL`, grouped under the top menu that holds its command, in menu order, then "Other" for
  actions with no menu entry. Each row: the action's name, its chord (or "None"), and ↺ (reset to default) shown only
  on a changed row. A dot marks a changed row, as on other pages. A filter at the top matches the name or the chord
  text.
- Profiles' shortcuts are listed too, under "Profiles", greyed, labelled "set on the Profiles page": not editable here,
  but visible so a clash can be seen.
- Recording: click a chord, and it shows "Press a key…"; the next key press with its modifiers is the new chord.
  Escape cancels, Backspace sets None. While recording, the press does nothing else in the dialog or the window. A
  chord the loader would refuse is refused with its message, under the row. That includes a menu chord (Ctrl or Alt
  plus a top menu's letter, while that modifier is a menu shortcut key, `schema/menu_chords.rs`): a menu cannot give
  its chord up, so there is no Replace for it; my call.
- A clash asks first: a line under the row says "<chord> already does <other action>. Use it here instead?" with Replace
  (the other action becomes None; a profile's own shortcut becomes Automatic, below) and Cancel. The dialog never holds a clash,
  so Save cannot fail on one. Clashes are judged by the loader's own rule for `[keys]` and `[[profiles]]` together.
- Save writes `[keys]`: a chord equal to the default removes the action's line; None writes `"none"`.
- While `[keys]` or `[[profiles]]` has an error in the file, the window runs on the last good value, which the file no
  longer says. So this page (and the Profiles page, for `[[profiles]]`) is read-only then, with a line saying the
  table has an error and Open config.toml beside it; a Save could otherwise replace the user's broken but hand-written
  table with the old values. My call.
- When `config.toml` changes while the dialog is open, a changed action row keeps your edit and the others follow the
  file, as other rows do; for profiles the unit is one profile, matched by name.
- The settings search finds the page by "shortcut", "key" and "binding"; the page's filter finds actions. My call:
  the dialog search does not list individual actions.

**Profiles editor** (owner's pick B in `profiles`):

- The Profiles page is the list: icon, name, command (or "Your shell"), shortcut (or its automatic Ctrl+Shift+N),
  in the file's order, which is the menus' order. Under it: + Add, and per row Duplicate, Delete, move up, move down.
- Clicking a profile opens its own page, "‹ Profiles  <name>", with: Name, Icon (up to 4 characters), Command (blank
  = your shell; the command field above), Starts in (This terminal's folder / A folder, with a path field),
  Environment (name/value rows, + to add, × to remove), Shortcut (the Shortcuts page's recorder, with its clash
  question; Backspace sets Automatic, shown as "Automatic (Ctrl+Shift+2)" or "Automatic (none free)": the file has no
  "no shortcut" for a profile, and a profile without one takes Ctrl+Shift+N by place when that chord is free, so a
  reorder moves those as it does today; my call, no schema change), Agent (None, Claude Code, and an id the file names that Jetty doesn't list, shown as is), A split starts
  (Automatic / The same profile / The default profile; "The same profile" disabled with an agent, as the loader
  requires). Each field is checked as the loader checks it, with its message under it.
- With no `[[profiles]]` in the file, the list shows the built-ins; the first edit writes the whole list, since a list
  in the file replaces the built-ins.
- Deleting the last profile is not allowed (the loader requires one). Renaming or deleting the default profile updates
  `default_profile` in the same Save (renamed: the new name; deleted: the key removed, so the first profile is the
  default). The default profile row stays on the Terminal page.
- Save: an unchanged profile's text stays as written. My call: an edited profile's keys change in place; a reorder,
  add or delete rewrites the `[[profiles]]` tables, and comments inside them are lost then; `docs/user/settings.md`
  says so.

### 6. Mouse wheel switches tabs

- New setting `tabs.wheel_switches`, default **on** (owner's ruling). Settings > Tabs & Windows, row "Mouse wheel
  switches tabs", subtitle "Over the tab bar". Applies now.
- On, with the pointer over the tab bar (any style, overflowing Wrap rows included), each wheel notch down selects the next tab, up the previous. A
  touchpad's smooth scroll adds up and steps a tab per notch's worth. My call: it stops at the first and last tab, no
  wrapping. A sideways scroll (or Shift+wheel) still scrolls a Scroll-style strip or overflowing Wrap rows, and
  either scrolls to keep the selected tab in view.
- Off: today's behaviour.

### 7. A workspace that ends no longer closes a switching window

- `retire_if_empty` stops emitting `Effect::CloseWindow` for the window showing the workspace. It emits a new effect
  saying workspace X ended while shown in window W. Other `CloseWindow` sources (restore, Quit and End Everything)
  stay as they are.
- The router handles the new effect: when W's window mode switches (`WindowMode::switches`: switcher or single) and the
  model has a detached workspace, W shows the most recently detached one. Otherwise W closes, as today. W shows
  nothing at that moment, so this is an attach, like an empty window's, not `switch_window`'s swap; the builder checks
  which path fits.
- The rule holds for every way a workspace ends, a tab dragged out of a switching window into another window included
  (`claim_dropped_tab` in `crates/jetty-server/src/router/windows.rs`): the window it left stays open and shows another
  workspace, and closes only when there is none (owner's ruling, 2026-12-13).
- End Workspace drops its own switch-before-ending and goes through the same effect, so there is one rule. Its
  user-visible behaviour does not change.
- Tests in `jetty-core` cover every retiring path (a terminal exits, close tab, close pane, a tab moved out of the
  workspace) emitting the new effect; tests in `jetty-server` cover switcher, single and window modes, with and
  without another detached workspace, a dragged-out last tab, and the owner's case: single window mode, `exit` in the last tab, another
  workspace detached, and the window stays and shows it.

## Left to the builder

- How the catalogue holds the list editors (new `Kind`s or page-drawn rows), as long as the catalogue tests still tie
  every key to the loader and the user docs, and the dialog search finds each new row.
- The exact chord recorder widget, and how the dialog keeps a recorded press from reaching key bindings.
- Whether the menu bar's upward menus reuse egui's popup placement or the menus' own layout.

## Suggested plans

Independent unless noted; each lands on its own.

1. **Workspace end switches** (item 7): `jetty-core`, `jetty-server`. Runs first; it's the bug.
2. **Tab bar and menu bar** (items 1, 2, 3, 6) and **Recently closed** (item 4): `jetty-config`, `jetty-ui`.
3. **Small editors** (item 5's fallback fonts, shell and open-files rows; the command split/join).
4. **Shortcuts page** (item 5) and the menu shortcut keys row, after plan 3 lands: it reuses the dialog's list-row
   work.
5. **Profiles editor** (item 5), after plans 3 and 4: it uses the command field and the chord recorder.

Each plan updates `docs/user/` for what it ships.
