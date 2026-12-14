# Tab Bar and Menu Bar Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Tab Style leaves the Tab menu; Recently closed moves to the Overview's status view; three new settings ship
with their Settings rows: `tabs.max_width_px` (Longest tab), `menus.position` (Menu bar position) and
`tabs.wheel_switches` (Mouse wheel switches tabs).

**Architecture:** Each new key is a field in `jetty-config`'s `[tabs]` or `[menus]` table with its own check, one
catalogue entry and one row in `docs/user/settings.md`; the dialog draws it from the catalogue. The window reads each
through `SettingsState::get()` every frame, so the dialog's preview and a reload apply at once. The tab bar
(`crates/jetty-ui/src/tabs/`) takes the longest tab and the wheel switch in `TabBarModel`, and caches its cuts as it
does today. The menu bar (`app/chrome.rs`, `menus/bar.rs`, `menus/mode_view.rs`) moves to a bottom panel and opens
its menus upward. The Overview's row builder (`overview/model.rs` and its children) moves the Recently closed rows
from the workspace view to the status view.

**Tech Stack:** Rust 2024; eframe/egui 0.38.0 (Task 1 re-checks the pin); toml / toml_edit through `jetty-config`; insta.
No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-13-tabs-menus-and-full-settings-design.md`, items 1, 2, 3, 4 and 6 (plan 2
of its five). Approved; its "My call" items are settled. **Binding:** `docs/engineering/standards.md` §1.1, §1.3,
§2, §3 and §4 ("Settings catalogue"); ADR-0006 (vocabulary).

**Execution worktree:** `scripts/new-worktree.sh tab-bar-and-menu-bar`. Every path, line and count below is as of
`7a06b293` and is a claim Task 1 checks.

## Decisions this plan takes

| Decision | The spec, or today | This plan's choice, and why | Cost if wrong |
|---|---|---|---|
| What "the whole tab" holds | Spec: "padding, markers and title"; default = `TITLE_MAX_W` (448) + fixed parts. Today the branch label is drawn after the 448-point title, uncapped, so a tab with a branch is wider than 448 + fixed. | `tabs.max_width_px` caps the whole tab, branch label included. Default **502.0**: 448 + 2×`PAD` (14) + `MARK_W` (14) + `TINT_W` (12) = 502; the 4-point `GAP` after a tab is not the tab's (`tab_width` adds it). A tab without a branch is cut exactly as today. With a branch, the text room is split: each part keeps up to half; what one leaves goes to the other. At the default, a long title beside a branch is cut shorter than today. | If the owner wants the branch outside the cap: one function (`split_room`) and one doc line change back. |
| A cap wider than the bar | 1200 points is wider than many windows. | The cap in effect is `min(max_width_px, the row's width)`: no tab runs past the bar's edge. | A tab clipped by the window instead of cut with "…". |
| "A slider with a number" | The dialog has no slider: `Kind::Float` draws an `egui::DragValue`. | `Kind::Float` gains `slider: bool`; true only for `tabs.max_width_px`, drawn as `egui::Slider` with its value box. Step 1.0 point (502 survives `snap_float`). Hint: "In points, the whole tab; a longer title ends in …". | A new `Kind` variant instead: jetty-ui's control match has a `_ => None` arm, so a forgotten variant would draw nothing; a new field fails to compile until handled. |
| Which entries preview | Spec: max width and menu position preview. | `tabs.max_width_px` and `menus.position`: `previews: true`. `tabs.wheel_switches`: `previews: false` (behaviour, not a look). | None worth noting. |
| How the wheel counts notches | Spec: a notch selects next/previous; touchpad deltas add up. | From the raw `egui::Event::MouseWheel` events (as the pane wheel does, `app/pointer.rs`): `Line` = 1 notch a line, `Point` = 1 notch per `ctx.options().input_options.line_scroll_speed` points (egui's own notch, 40 on native), `Page` = 1 notch a page. Only events with no modifiers held and a vertical-dominant delta (`|y| > |x|`) count; down is next. A `crate::pointer::WheelAccum` keeps the fraction; whole notches past the first or last tab are dropped, and the fraction is dropped when the pointer leaves the bar. | Reading `smooth_scroll_delta` instead: egui spreads a notch over frames, so a notch's step would land a few frames late and its count would depend on frame timing. |
| The wheel against egui's ScrollArea | Today a plain wheel scrolls overflowing Wrap rows; the Scroll strip takes only sideways (`Style::always_scroll_the_only_direction` is false). | While switching is on and the pointer is over the bar, the bar rewrites the frame's `InputState::smooth_scroll_delta` before its rows draw: Scroll style `(x, 0)`, Wrap style `(0, x)`. The vertical wheel is the switch's; a sideways scroll or Shift+wheel (egui turns Shift+wheel into x) scrolls the strip or the rows. Off: untouched. | The spec says a sideways scroll "still" scrolls Wrap rows; today it does not (finding). This choice makes it so. |
| A notch before the server's answer | `cycle_tab` steps from the mirror's active tab, which changes only when the server echoes `SelectTab`. | The wheel keeps a pending `(from, to)`: while the mirror's active tab is still `from` and `to` still exists, the next notch steps from `to`. Any other active tab clears it. | A fast spin loses notches (two frames send the same `SelectTab`). |
| How the menu bar knows it opens upward | `menu_bar` takes 7 arguments; an 8th trips clippy's `too_many_arguments`. | The bar reads its own place: `opens_upward(bar, window)` is true when the bar's centre is below the window's. Menu mode's first drop-down then aligns `RectAlign::TOP_START`; submenus keep `RIGHT_START` (egui flips them to stay on screen). | A position argument through a new struct: more plumbing, same behaviour. |
| Tab Style's menu fact | `WindowFacts::tab_style` exists for the Tab Style radio only. | Removed with the submenu (Task 1 confirms no other reader). | None. |
| The repo toast and a bottom menu bar | The toast is anchored to the window's bottom-right (`app/workspaces.rs`), over a bottom bar's Overview button. | It anchors to the panes' area (`mirror.layout_area()`), as the notice does (`app/notice.rs`). | The Overview button is covered while a toast shows. |
| `menus.position`'s type | New. | `jetty_config::MenuPosition { Top (default), Bottom }`, serde lowercase, `#[non_exhaustive]`, a twin of `TabPosition`. | None. |

## Global Constraints

- Work only in the worktree; never commit on `main`; never base work on an unlanded branch.
- TDD: each new test is seen failing once, with its failure message recorded in the task's report.
- Per task: `cargo fmt --all`, `cargo clippy -p jetty-config -p jetty-ui --all-targets -- -D warnings`,
  `cargo test -p jetty-config -p jetty-ui`, with the `test result:` counts reported ("Passed: N, Failed: 0").
- `jetty-config` has no GUI; `jetty-core` is not touched (standards §1).
- The catalogue is the one list of single-value settings; a new key is one entry plus one row in its table in
  `docs/user/settings.md` (`| \`key\` | default | range |` under its `` ## `[table]` `` heading). The dialog renders
  from the catalogue: no per-key widget code beyond the `slider` flag's control.
- The dialog saves only the keys changed and keeps the rest of the file as written.
- UI: roomy, Inter, bordered controls, no lines between areas, quiet fills; nothing moves or reflows on a key press.
- No per-frame allocation in the tab bar or the menu bar; no sleeps in tests (wait on frames and state).
- Snapshot changes (`insta`; `cargo-insta` is not installed): run the named test with `INSTA_UPDATE=always`, then read
  every `.snap` diff and confirm it shows only the change the task names.
- Vocabulary: window, workspace, tab, terminal, session (ADR-0006). UI copy as the spec gives it: rows "Longest tab",
  "Menu bar position" (Top / Bottom), "Mouse wheel switches tabs" with the hint "Over the tab bar".
- Conventional Commits scoped by crate (`feat(jetty-config,jetty-ui): …`), staged by path, one commit per task unless
  a step says otherwise. Read `git show --stat` after each commit.
- Keep a ledger of rulings (deviation, reason, cost if wrong); Task 7 writes it into this file.

## Review Focus

1. **A long title beside a long branch label, at any Longest tab, in a narrow window.** The tab is never wider than
   the cap or the bar, and the title, the branch and the marker slot never overlap. *Task 4.*
2. **A fast wheel spin before the server answers.** Every notch moves one tab. *Task 6: the pending-target tests.*
3. **A long list menu (Go to Tab with 200 tabs, Recently Closed) opened from a bottom menu bar, by mouse and from menu
   mode.** It stays inside the window, above the bar, and scrolls with its highlighted row in view. *Task 5.*
4. **A touchpad's sideways swipe with vertical jitter, or Shift+wheel, over the tab bar.** It scrolls the strip or
   the rows and never switches tabs. *Task 6.*
5. **A toast while the menu bar is at the bottom.** The repo toast never covers the bar. *Task 5.*

## Out of scope

- Spec items 5 and 7 (plans 1 and 3 to 5). The foot notes pointing to `config.toml` stay.
- A Tab-menu entry, action or palette command for the menu bar's position (the spec adds none).
- Vertical tabs.

---

## Task 1: Pre-flight

- [ ] Create the worktree (`scripts/new-worktree.sh tab-bar-and-menu-bar`). Run `scripts/check.sh`; stop if it is
      not green. Record its counts and `cargo test -p jetty-ui -- --list 2>/dev/null | grep -c ': test$'` in the ledger.
- [ ] Find other plans of the spec that landed since `7a06b293`:
      `git log --oneline 7a06b293..main -- crates/jetty-config/src/schema/catalogue.rs crates/jetty-config/src/schema/catalogue crates/jetty-ui/src/app/settings_dialog docs/user/settings.md crates/jetty-ui/src/menus crates/jetty-ui/src/tabs crates/jetty-ui/src/overview/model`.
      For each hit, re-read the files this plan names and adjust the tasks; a changed `Kind` (plan 3 may add list
      kinds) is a ruling.
- [ ] Re-check the tab's arithmetic: `git grep -n 'const TITLE_MAX_W\|const PAD\|const GAP\|const MARK_W\|const TINT_W\|const TINT_D' -- crates/jetty-ui/src/tabs.rs crates/jetty-ui/src/tabs/cache.rs`
      and `fn tab_width`. Expect 448, 14, 4, 14, `TINT_D + 6.0` with `TINT_D` 6, and
      `text_w + 2.0 * PAD + GAP + MARK_W + TINT_W`. If any differs, recompute the default (title cap + 2×PAD + MARK_W +
      TINT_W) and use it in Tasks 4's code and docs. Confirm the branch label is still outside the title's cap
      (`refresh` adds `PAD / 2.0 + measure(b)`; `paint_tab_face` draws `deco.branch` after the title).
- [ ] Re-check the egui facts the wheel and the menus rely on, in `~/.cargo/registry/src/*/egui-<pinned>/`
      (`grep -A2 'name = "egui"' Cargo.lock`): `Event::MouseWheel { unit, delta, phase, source, modifiers }` and that
      `InputState::begin_pass` passes the event's own `modifiers` to `WheelState::on_wheel_event`;
      `pub smooth_scroll_delta` on `InputState`; `InputOptions::line_scroll_speed` (40.0 native) reachable as
      `ctx.options(|o| o.input_options.line_scroll_speed)`; `ScrollArea` consumes only `smooth_scroll_delta[d]` unless
      `Style::always_scroll_the_only_direction` (default false; `git grep -n always_scroll_the_only_direction crates`
      prints nothing); `MenuButton::ui` builds `Popup::menu(&response)` with no align setter; `Popup::get_best_align`
      tries `rect_align`, then its `symmetries()`, then `RectAlign::MENU_ALIGNS`; `SubMenu` aligns `RIGHT_START`. A
      changed fact changes the step that relies on it: record a ruling.
- [ ] Confirm the code facts: `git grep -n '\.tab_style\b' -- crates/jetty-ui/src` lists only `command.rs`,
      `app/command.rs`, `menus/layout.rs` and `menus/tests.rs` for `WindowFacts::tab_style`;
      `git grep -n 'Slider' -- crates/jetty-ui/src/app/settings_dialog` prints nothing;
      `git grep -n 'TabBarModel {\|menu_bar(' -- crates` lists `app/chrome.rs`, `tabs/tests.rs`,
      `menus/scroll_tests.rs`, `menus/tests.rs`; `git grep -n 'MenuSettings {' -- crates` lists
      `schema/menu_chords.rs` (a literal that needs `..MenuSettings::default()` once a field is added);
      `git grep -n 'RIGHT_BOTTOM' -- crates/jetty-ui/src` lists the repo toast in `app/workspaces.rs`.
- [ ] Locate the test bases the tasks name (each must exist; a renamed one is a ruling): `tab_bar_tests::two_tabs`,
      `chrome.rs`'s `chrome_frame` and `many_tabs`, `menus/scroll_tests.rs`'s `bar_frame`, `area_rects`,
      `assert_inside_the_window`, `tabs`, `facts` and `go_to_tab_with_two_hundred_tabs_fits_the_window_and_scrolls`,
      `app/menus.rs`'s `opened_at`, `entry_at`, `title_look`, `index_of`, `click`, `tabs/tests.rs`'s `Bar`,
      `draw_bar`, `chrome_bar`, `wide_bar`, `settings/tests.rs`'s `activity_panel_settings_validate` and
      `tab_position_parses_and_rejects_left`, `settings_dialog/tests.rs`'s `an_edit_previews_and_discard_restores`,
      `control`, `click`, `app/dialogs/tests.rs`'s `dialog_and_toast_at`, `overview/tests.rs`'s `all_rows`,
      `status_list`, `workspace_list`, `by_status`, and `overlay_tests.rs`'s `by_workspace`.

## Task 2: Tab Style leaves the Tab menu

**Files:** Modify `crates/jetty-ui/src/menus/layout.rs`, `crates/jetty-ui/src/command.rs` (`WindowFacts`),
`crates/jetty-ui/src/app/command.rs` (`window_facts`), `crates/jetty-ui/src/menus/tests.rs`,
`crates/jetty-ui/src/menus/scroll_tests.rs`, `crates/jetty-ui/src/app/menus.rs` (tests), `docs/user/settings.md`,
`docs/user/keyboard.md`.

**Interfaces:** Produces: `WindowFacts` without `tab_style`. `Action::TabStyleWrap`/`TabStyleScroll`,
`CommandId::TabStyleWrap`/`TabStyleScroll` and `Command::SetTabStyle` stay.

- [ ] **Tests first.** In `menus/tests.rs`: `tab_labels(&full(&f))` (the test listing the Tab menu) loses
      `"Tab Style"`; `tab_menu_offers_tab_style_and_position` becomes `tab_menu_offers_tab_position_only`: Tab
      Position as today, and `assert!(tab.iter().all(|e| e.label != "Tab Style"))`; `PALETTE_ONLY` gains
      `CommandId::TabStyleWrap` and `CommandId::TabStyleScroll`; `every_old_item_is_still_in_the_menus` drops the
      Wrap and Scroll rows (owner's ruling: the spec's item 1). In `scroll_tests.rs`, `fixed == ["Tab Position"]`.
      The tests that use Tab Style as "a submenu" (`menus/tests.rs`
      `in_menu_mode_a_click_opens_a_submenu_and_runs_an_entry_inside_one`; `app/menus.rs`
      `a_click_opens_a_submenu_in_menu_mode`, `a_click_runs_an_entry_inside_a_submenu`,
      `a_click_on_the_open_submenu_s_parent_keeps_it_open`) use Tab Position and its "Top"/"Bottom" entries, and
      assert `app.settings.tab_position()`. The palette test in `app/dialogs/tests.rs` ("Tab Style: Scroll" saves
      `tabs.style`) stays unchanged and must keep passing.
- [ ] Run `cargo test -p jetty-ui menus`: expect `tab_menu_offers_tab_position_only`, the label list and the
      placement test (`every_command_is_placed_or_palette_only`: Tab Style commands placed twice) to fail.
- [ ] Remove the Tab Style `Item::Submenu` from `TAB` and `WindowFacts::tab_style` (and its `TabStyle` imports).
      Update `TAB`'s doc comment ("the tab bar's position").
- [ ] Run `cargo test -p jetty-ui`: all pass.
- [ ] Docs: `settings.md` line 25 names "Tab Position" instead of "Tab Style"; the `[tabs]` note says "The Tab menu's
      Tab Position entries write `position`; `style` is in Settings > Tabs & Windows and in the command palette (Tab
      Style: Wrap, Tab Style: Scroll)", the palette names `app/dialogs/tests.rs` picks.
      `keyboard.md`: drop "Tab Style **s**" (line 88), the Tab Style letters sentence (line 94: keep Tab Position's),
      and "Tab Style" from line 200's list.
- [ ] Gate (Global Constraints), then commit: `feat(jetty-ui): Tab Style leaves the Tab menu; Settings and the palette keep it`.

## Task 3: Recently closed moves to the status view

**Files:** Modify `crates/jetty-ui/src/overview/model.rs`, `model/status.rs`, `model/workspace.rs`, the tests that
build the section (`overview/tests.rs`, `overview/overlay_tests.rs`, `app/overview_tests.rs`, found by
`git grep -n 'ClosedHeader\|Row::Closed\|toggle_closed' -- 'crates/jetty-ui/src/**/*tests*'`), their snapshots under
`crates/jetty-ui/src/overview/snapshots/`, `docs/user/notifications-and-tray.md`.

**Interfaces:** `status_view(order, closed: &[SessionView], query, collapsed, here, keep, out)`;
`workspace_view` loses `closed`. `rows(...)` keeps its signature.

- **Requirement:** By status, after the status headings and Quiet, comes Recently closed: header `Row::ClosedHeader`
  then `Row::Closed` rows, folded by `Collapsed::closed()` unless searching, filtered by the lowercased query on the
  session's title, absent when no session is left, as the workspace view builds it today (move the builder; one
  builder). By workspace: no Recently closed, whatever the filter. Rows' order, search, fold, keyboard selection and
  Reopen are otherwise unchanged. `rows()`'s doc says so.
- [ ] **Tests first** (`overview/tests.rs`, base `all_rows` and `status_list`):
      `recently_closed_follows_quiet_in_the_status_view` (a view with a Needs-you terminal, an idle one and two closed
      sessions, `Collapsed::with_folds(false, false)`: the rows end `QuietHeader, <quiet row>, ClosedHeader { count: 2, collapsed: false },
      Closed, Closed`); `the_workspace_view_lists_no_recently_closed` (`all_rows` with closed sessions: no
      `ClosedHeader`, no `Closed`); `a_folded_quiet_still_shows_recently_closed_after_it` (`Collapsed::default()`: `QuietHeader { collapsed: true }`
      then `ClosedHeader`); and
      `searching_the_status_view_finds_a_closed_session_by_title` (query "htp" → no row; "htop" → its `Closed` row,
      with the section folded). Then re-point every existing test whose subject is the section (Task 1's grep:
      `snapshot_collapsed_and_closed`, the selectable-header test near `overview/tests.rs:854`, the `row_actions`
      test near 1003, the Reopen outcomes near 1367, `search_opens_folded_workspaces_and_recently_closed`,
      `overlay_tests::recently_closed_folds_from_the_keyboard`) to the status grouping (`status_list("")`,
      `by_status`). A snapshot of the workspace view that showed the section loses it.
- [ ] Run `cargo test -p jetty-ui overview`: the four new tests fail; the re-pointed ones fail.
- [ ] Move the builder; update the module docs of `model.rs`, `status.rs`, `workspace.rs`.
- [ ] Run with `INSTA_UPDATE=always` for the snapshot tests that changed; read each `.snap` diff (only the section's
      move or removal). Run `cargo test -p jetty-ui`: all pass.
- [ ] Docs (`notifications-and-tray.md`): Recently closed is in the status view, after Quiet, folded as before; search
      finds a closed session's title there; drop "(Recently closed is in the workspace view only)", "Recently closed
      is listed only in the workspace view", and the workspace view's "**Recently closed** lists sessions you can
      restore" (move that sentence to the status view's bullet).
- [ ] Gate, then commit: `feat(jetty-ui): Recently closed moves to the Overview's status view`.

## Task 4: Longest tab (`tabs.max_width_px`)

**Files:** Modify `crates/jetty-config/src/schema/settings/sections.rs` (`TabSettings`), `schema/settings.rs` and
`src/lib.rs` (exports), `schema/settings/tests.rs`, `schema/catalogue.rs` (+ `catalogue/tests.rs`),
`crates/jetty-ui/src/app/settings_dialog/controls.rs` (+ `settings_dialog/tests.rs`), `crates/jetty-ui/src/tabs.rs`,
`tabs/cache.rs`, `tabs/tab.rs`, `tabs/tests.rs`, `crates/jetty-ui/src/app/chrome.rs`, `docs/user/settings.md`.
`schema/edit.rs` needs no change (its edits are by key and value; Task 1's grep shows no per-key code outside its tests).

**Interfaces:**
- Produces (jetty-config): `TabSettings::max_width_px: f32` (default `TAB_MAX_WIDTH_DEFAULT`);
  `pub const TAB_MAX_WIDTH_MIN: f32 = 96.0`, `TAB_MAX_WIDTH_MAX: f32 = 1200.0`, `TAB_MAX_WIDTH_DEFAULT: f32 = 502.0`,
  exported beside `ACTIVITY_PANEL_WIDTH_MIN`; `Kind::Float { min, max, step, percent, slider: bool }`.
- Produces (jetty-ui): `TabBarModel::max_width: f32`; in `tabs/cache.rs`: `pub(super) const FIXED_W: f32` (2×PAD +
  MARK_W + TINT_W), `pub(super) fn split_room(budget: f32, title_w: f32, branch_w: f32) -> (f32, f32)`,
  `pub(super) fn short_title_into(title: &str, room: f32, glyph: impl Fn(char) -> f32, out: &mut String)`,
  `TabBarCache::refresh(&mut self, tabs: &[TabView], decos: &[TabDeco], font_key: u64, max_width: f32, measure:
  impl FnMut(&str) -> f32, glyph: impl Fn(char) -> f32) -> bool`; `TabBarCache` gains `branches: Vec<String>` (cut
  labels, one per tab) and `max_width: f32` (as last cut); `TabFace` gains `branch: Option<&'a str>`, which
  `paint_tab_face` draws instead of `deco.branch`. `TITLE_MAX_W` goes.

- **Requirement (config):** `[tabs] max_width_px` loads a number (a TOML integer too) in 96.0..=1200.0; anything else,
  NaN and infinities included, is a `TabSettings` problem placed at `max_width_px`, message
  `tabs.max_width_px <v> is out of range 96.0..=1200.0`. Catalogue entry after `tabs.position`: label "Longest tab",
  hint "In points, the whole tab; a longer title ends in …", `Kind::Float { min: 96, max: 1200, step: 1, percent:
  false, slider: true }`, `Applies::Now`, `previews: true`. Every other `Kind::Float` entry gets `slider: false`.
- **Requirement (dialog):** a `slider` entry draws `egui::Slider` over `min..=max` with its value box, snapped by
  `snap_float`; the row looks like the dialog's other bordered controls.
- **Requirement (tab bar):** the text room is `cap − FIXED_W` where `cap = min(max_width, bounds.width)` (the row's
  width `prepare` computes; compute it before `refresh`). `split_room(budget, title_w, branch_w)` (`branch_w` includes
  the `PAD / 2` lead; 0 without a branch): both fit → both whole; else a part at most half the budget keeps its width
  and the other gets the rest; else each gets half; a non-finite or negative budget gives `(0, 0)`. The title is cut
  to its room with `elide_into` (empty stays "Terminal"); the branch label to its room less the lead, dropped when not
  even "…" fits. The cached width is `min(tab_width(text), cap + GAP)`. A change of `max_width` (or of the cap
  through the bar's width) re-cuts; nothing else re-measures (the same key rule as today).

- [ ] **Config tests first.** `settings/tests.rs`: `tab_settings_validate`, modelled on
      `activity_panel_settings_validate`: default `502.0`; `96.0`, `1200.0` and the integer `300` load (`300.0`; if
      the loader refuses an integer for an `f32`, that is a finding: record it and write the doc's values as decimals);
      `"95.9"`, `"1200.5"`, `"nan"`, `"inf"`, `"-502.0"` fail with `ConfigError::Invalid` naming `tabs.max_width_px`.
      Add the `docs/user/settings.md` row to `[tabs]`: `| \`max_width_px\` | \`502.0\` | 96.0 to 1200.0; the widest a
      tab may be, in points: padding, markers, title and branch label; a longer title ends in "…" |`, and a sentence
      under the table: the default is the 448-point title room that never cuts a 32-letter Latin title, plus the tab's
      54 fixed points; a tab is never wider than the bar. `catalogue/tests.rs`:
      `the_longest_tab_is_the_only_slider` (entry exists, `Kind::Float` with `slider` true, min 96, max 1200, step 1;
      every other `Float` has `slider` false).
- [ ] Run `cargo test -p jetty-config`: expect `tab_settings_validate`, `every_documented_key_has_an_entry` and
      `the_longest_tab_is_the_only_slider` to fail (the last two do not compile until `slider` exists: add the field
      first with no entry, run again, and record the failures).
- [ ] Implement the field, the custom `Default` for `TabSettings`, its `Check`, the exports and the entry. Run
      `cargo test -p jetty-config`: all pass (the catalogue tests now cover the entry's default, range, doc row and
      edit round trip).
- [ ] **Dialog test first** (`settings_dialog/tests.rs`, base `an_edit_previews_and_discard_restores`):
      `the_longest_tab_slider_previews_and_cancel_restores`: open the dialog on Tabs & Windows, press at the left end
      of the slider rail beside "Longest tab" (`control`), expect the draft dirty and
      `app.settings.get().tabs.max_width_px == 96.0`; Escape, Discard → back to 502.0. Run it: fails (a DragValue).
      Implement the slider in `controls.rs`; run `cargo test -p jetty-ui settings_dialog`: passes, and
      `numbers_snap_to_the_step_and_range` still passes.
- [ ] **Tab bar tests first** (`tabs/tests.rs`; `Bar` gains a `max_width` field, default 502.0, passed in its model):
      `split_room_shares_the_text_room` (budget 100: (40, 30) → (40, 30); (80, 30) → (70, 30); (30, 90) → (30, 70);
      (80, 90) → (50, 50); (0, 0) → (0, 0); budget `f32::NAN` or −5 → (0, 0)); `the_default_keeps_the_448_point_title_room`
      (`TAB_MAX_WIDTH_DEFAULT - FIXED_W == 448.0`; carry `TITLE_MAX_W`'s 32-"W" derivation into this test's doc);
      `a_32_letter_latin_title_is_not_cut` and `long_titles_are_cut_and_empty_ones_named` keep passing at the default
      (`short_title` passes the default's room); `no_tab_is_wider_than_the_longest_tab` (`chrome_bar`, a 300-letter
      title and the 24-letter-cut branch "feature/" + 40 letters, for max 96, 200, 502 and 1200 in a 1600-wide bar:
      every `cache.widths[i] - GAP <= max`, and the title, branch and `marker_slot` do not overlap, as
      `a_branch_label_beside_a_medium_title_neither_overlaps_nor_widens` checks); `a_tab_is_never_wider_than_the_bar`
      (max 1200 in the 600-wide `Bar`: `widths[i] - GAP <= 600`); `at_96_a_tab_shows_some_of_its_title` (the cut
      title has at least one character before "…"); `a_new_longest_tab_cuts_again` (extend
      `the_cut_is_the_same_on_two_frames`: `refresh` with the same key and max returns false without measuring; with
      another max returns true and the titles change).
- [ ] Run `cargo test -p jetty-ui tabs`: the new tests fail.
- [ ] Implement in `tabs/cache.rs`, `tabs/tab.rs`, `tabs.rs` (module doc: the cap and the split), and pass
      `self.settings.get().tabs.max_width_px` in `app/chrome.rs`. Run `cargo test -p jetty-ui`: all pass.
- [ ] Docs: `settings.md`'s preview list (line 35) already says "tabs"; no change. Gate, then commit:
      `feat(jetty-config,jetty-ui): tabs.max_width_px sets the longest tab, with a slider in Settings`.

## Task 5: Menu bar position (`menus.position`)

**Files:** Modify `crates/jetty-config/src/schema/settings/sections.rs` (`MenuSettings`, new `MenuPosition`),
`schema/settings.rs`, `src/lib.rs`, `schema/menu_chords.rs` (its literal), `schema/settings/tests.rs`,
`schema/catalogue.rs`, `crates/jetty-ui/src/app/chrome.rs`, `crates/jetty-ui/src/menus/bar.rs`, `menus/mode_view.rs`,
`menus/list_scroll.rs`, `menus.rs` (module list), create `crates/jetty-ui/src/menus/placement_tests.rs`, modify
`menus/scroll_tests.rs` (its harness takes a side), `crates/jetty-ui/src/app/workspaces.rs` (toast), tests in
`app/chrome.rs`, `app/tab_bar_tests.rs`, `app/dialogs/tests.rs`, `settings_dialog/tests.rs`; `docs/user/settings.md`,
`docs/user/keyboard.md`.

**Interfaces:** Produces: `jetty_config::MenuPosition { Top, Bottom }`; `MenuSettings::position: MenuPosition`;
`menus::bar::opens_upward(bar: Rect, window: Rect) -> bool` (`pub(super)`); `scroll_tests::bar_frame_at(h, side:
MenuPosition, cx, mode, highlight, events) -> (Option<MenuPick>, Drawn)`, with `bar_frame` calling it with `Top`.

- **Requirement:** `menus.position` (`"top"` default, `"bottom"`; anything else a parse error) in `[menus]`; catalogue
  entry in Tabs & Windows after `tabs.max_width_px`: label "Menu bar position", no hint, `Kind::Choice(&[("top",
  "Top"), ("bottom", "Bottom")])`, `Applies::Now`, `previews: true`. At the bottom the menu bar is the window's
  outermost strip (draw its panel with `egui::Panel::bottom("jetty-menu")` first, so a bottom tab bar sits between it
  and the panes); with the tab bar at the top nothing else moves. A drop-down opened from a bottom bar, by mouse or
  menu mode, has its bottom edge on the bar's top, its items in their usual order; a submenu opens beside its entry
  and stays on screen; a list drop-down is never taller than the room between the window's top and the bar (less a
  row), and scrolls. Menu mode, letter hints and chords are unchanged. The tab bar's drop-downs ("▾" and the workspace
  switcher) stay inside the window and off the tab bar with both bars at the bottom. The repo toast never overlaps the
  menu bar or the tab bar.
- [ ] **Config tests first:** extend `menus_defaults_and_values` (default `Top`; `position = "bottom"` loads `Bottom`;
      `position = "left"` is `ConfigError::Parse`). Add the `[menus]` row: `| \`position\` | \`"top"\` | \`"top"\` or
      \`"bottom"\`; at the bottom the menu bar is the window's bottom strip and menus open upward |`. Run `cargo test -p
      jetty-config`: these and `every_documented_key_has_an_entry` fail. Implement; run: all pass.
- [ ] **Placement tests first** (`menus/placement_tests.rs`, on `bar_frame_at(…, MenuPosition::Bottom, …)` and
      `scroll_tests`' `facts`, `tabs`, `area_rects`, `assert_inside_the_window`; settle 4 frames after each open):
      `opens_upward_is_true_only_below_the_middle` (pure: bar at the window's top → false; at its bottom → true);
      `a_menu_clicked_open_from_a_bottom_bar_opens_above_it` (click "Tab": every area inside the window; the drop-down
      area's bottom ≤ the bar's top + 0.5; "New Tab" is drawn above "Tab Position");
      `menu_mode_opens_above_a_bottom_bar` (`MenuBarMode::Open(vec![TAB_MENU])`, same assertions);
      `a_submenu_from_a_bottom_bar_stays_on_screen` (`Open(vec![TAB_MENU, <Tab Position>])`, every area inside the
      window, none overlapping the bar); `a_long_list_from_a_bottom_bar_fits_above_it_and_scrolls` (200 tabs, Go to
      Tab, by mouse hover and by `Open` with highlight on the last row: inside the window, above the bar, the
      highlighted row drawn). Run `cargo test -p jetty-ui placement`: they fail to compile, then (after
      `bar_frame_at`) fail on placement. Record which pass already: egui's own flip may already place the
      mouse-opened menu (Task 1's `get_best_align` finding).
- [ ] Implement `opens_upward`, menu mode's `TOP_START` root, and the list cap. If the mouse-opened test still fails,
      open the bar's titles with `egui::Popup::menu(&response).align(RectAlign::TOP_START)` while keeping
      `MenuButton`'s hover-to-switch between open menus (pinned by the existing bar tests that hover across titles),
      and record the ruling. Run `cargo test -p jetty-ui menus`: all pass.
- [ ] **Window tests first.** `app/chrome.rs`: `the_bottom_menu_bar_is_the_outermost_strip` (`chrome_frame` over
      `many_tabs(3)`; for tabs Top and Bottom with `menus.position = Bottom` set through `settings.get_mut()`: the
      "File" title (`title_look`-style text search) lies below `mirror.area()` and below every `windows.tab_rects()`
      rect; the panes' area has the same height as with both bars at the top, within 0.5).
      `app/tab_bar_tests.rs`: `the_tab_bars_drop_downs_stay_inside_the_window_at_the_bottom` (base `two_tabs`, both
      bars Bottom, switcher window mode; click "▾", then the switcher: each drop-down inside the window and above the
      tab bar). `app/dialogs/tests.rs` (base `dialog_and_toast_at`): `the_repo_toast_clears_a_bottom_menu_bar`.
      `settings_dialog/tests.rs`: `the_menu_bar_position_previews_and_cancel_restores` (pick Bottom on the row: the
      "File" title moves below the panes before Save; Discard → back on top). Run: they fail.
- [ ] Implement the panel side in `app/chrome.rs` (a `match` with `_ => top`, as `TabPosition` has) and the toast's
      anchor; update `app/chrome.rs`'s and `menus/bar.rs`'s module docs. Run `cargo test -p jetty-ui`: all pass.
- [ ] Docs: `settings.md` preview list (line 35) adds "the menu bar's position"; `keyboard.md`'s menu-bar paragraph says
      the bar can sit at the bottom (`[menus] position`), where menus open upward.
- [ ] Gate, then commit: `feat(jetty-config,jetty-ui): menus.position puts the menu bar at the top or the bottom`.

## Task 6: Mouse wheel switches tabs (`tabs.wheel_switches`)

**Files:** Modify `crates/jetty-config/src/schema/settings/sections.rs`, `schema/settings/tests.rs`,
`schema/catalogue.rs`; create `crates/jetty-ui/src/tabs/wheel.rs`; modify `crates/jetty-ui/src/tabs.rs`
(module list and doc, `TabBarModel`, `TabBarCache`, `tab_bar`), `tabs/tests.rs`, `crates/jetty-ui/src/app/chrome.rs`,
`app/tab_bar_tests.rs`; `docs/user/settings.md`, `docs/user/keyboard.md`.

**Interfaces:**
- Consumes: `crate::pointer::WheelAccum::add(&mut self, notches: f32) -> i32`; `TabBarModel` and `TabBarCache` from
  Task 4.
- Produces: `TabSettings::wheel_switches: bool` (default true); `TabBarModel::wheel_switches: bool`; in
  `tabs/wheel.rs`: `pub(super) fn wheel_notches(events: &[egui::Event], notch_points: f32) -> f32` (positive: toward
  the next tab) and `#[derive(Default)] pub(super) struct TabWheel` with `fn step(&mut self, notches: f32, tabs:
  &[TabView], active: usize) -> Option<TabId>` and `fn leave(&mut self)`; `TabBarCache` gains `wheel: TabWheel` and
  `area: Rect` (the bar's rect last frame).

- **Requirement:** catalogue entry after `tabs.max_width_px`: label "Mouse wheel switches tabs", hint "Over the tab
  bar", `Kind::Switch`, `Applies::Now`, `previews: false`. With it on, no tab being dragged, and the pointer over last
  frame's bar rect (`ui.rect_contains_pointer(cache.area)`, so a popup or dialog above the bar shields it), the bar
  counts `wheel_notches` (rules in the decisions table) and steps from the active tab, clamped at the ends, picking
  `Command::SelectTab` (so `app/command.rs` sends it); it then rewrites `smooth_scroll_delta` as the decisions table
  says before the rows draw. Off: nothing changes from today. The active tab is brought into view as today (`reveal`).
- [ ] **Config tests first:** a default-and-load assertion in the `[tabs]` test (`wheel_switches` default true; `false`
      loads; `"yes"` is a parse error). Add the `[tabs]` row: `| \`wheel_switches\` | \`true\` | \`true\` or
      \`false\`; the wheel over the tab bar selects the next or previous tab, stopping at the ends; Shift+wheel or a
      sideways scroll scrolls the bar |`. Run `cargo test -p jetty-config`: fails. Implement; run: passes.
- [ ] **Model tests first** (`tabs/wheel.rs`): `wheel_notches_counts_plain_vertical_notches` (Line (0, −1) → 1.0;
      Line (0, 2) → −2.0; Point (0, −40) with notch 40 → 1.0; Point (0, −10) → 0.25; Page (0, −1) → 1.0; two events
      in one frame add); `wheel_notches_ignores_what_is_not_a_plain_vertical_wheel` (Shift, Ctrl or Alt held → 0;
      (−3, −1) sideways-dominant → 0; NaN or infinite delta → 0; `TouchPhase::Start`/`End` with zero delta → 0;
      non-wheel events → 0). `TabWheel` over tabs 1..=4 (ids), active index given:
      `a_notch_steps_one_tab_and_stops_at_the_ends` (active 0, +1 → tab 2; active 3, +1 → None; active 0, −1 → None);
      `overshoot_at_the_end_is_dropped` (active 3: +5 → None, then −1 → tab 3); `fractions_add_up` (+0.5 → None, +0.5 →
      tab 2); `leaving_the_bar_drops_the_fraction` (+0.9, `leave()`, +0.2 → None);
      `notches_before_the_answer_each_count` (active 0: +1 → tab 2; still active 0: +1 → tab 3);
      `the_answer_or_a_click_resets_the_base` (after the pending tab 3: active now index 2 (tab 3) → +1 → tab 4; or
      active index 0 after a click elsewhere → +1 → tab 2); `a_closed_target_is_forgotten` (pending tab 3, tabs now
      without it → step from the active tab); `an_active_index_out_of_range_steps_nowhere`.
- [ ] Run `cargo test -p jetty-ui wheel`: fail. Implement `tabs/wheel.rs`; run: pass.
- [ ] **Bar tests first** (`tabs/tests.rs`, `Bar` gains `wheel_switches`, default true; wheel events built as in
      `scroll_tests::page_down`): `a_notch_over_the_bar_selects_the_next_tab` (Scroll style, five tabs, active 0,
      pointer over tab 0, Line (0, −1) → `Some(Command::SelectTab(TabId::from(1)))`; wheel up at active 0 → `None`);
      `the_wheel_off_the_bar_or_with_switching_off_selects_nothing`; `shift_wheel_scrolls_the_strip_and_selects_nothing`
      (30 tabs, Scroll style, 30 frames of `STEP` after a Shift+wheel down: tab 0's rect moved left; no command);
      `a_plain_wheel_over_overflowing_wrap_rows_does_not_scroll_them` (`Bar` 600×150, 60 tabs, Wrap, active last: a
      notch down → no command, rows unmoved after 30 frames); `shift_wheel_scrolls_overflowing_wrap_rows` (same bar,
      active 0: Shift+wheel down → the first row moves up; no command); `with_switching_off_the_wheel_scrolls_wrap_rows_as_before`;
      `no_switch_while_a_tab_is_dragged` (base `start_drag`).
- [ ] Run `cargo test -p jetty-ui tabs`: fail. Implement in `tabs.rs` (and pass `wheel_switches` in `app/chrome.rs`).
      Run: pass.
- [ ] **Window test first** (`app/tab_bar_tests.rs`, base `two_tabs`): `the_wheel_over_the_tab_bar_sends_select_tab`
      (a notch down over tab 1's rect → `ClientMsg::SelectTab { tab: TabId::from(2) }` among `take_sent()`; the same
      notch over a pane sends no `SelectTab`; with the settings dialog open, none). Run: fails if Task 6's glue is
      missing anywhere; then passes. Run `cargo test -p jetty-ui`: all pass.
- [ ] Docs: `keyboard.md`'s mouse section (line ~178, "The wheel") gains a bullet: over the tab bar the wheel selects
      the next or previous tab (`[tabs] wheel_switches`), Shift+wheel scrolls the bar.
- [ ] Gate, then commit: `feat(jetty-config,jetty-ui): the mouse wheel over the tab bar switches tabs`.

## Task 7: Close the plan

- [ ] Rebase first, before any closing text is written (specs-and-plans, "Executing"). Look for other plans that
      touched this plan's files
      (`git log --oneline <base>..main -- crates/jetty-config/src/schema crates/jetty-ui/src/menus crates/jetty-ui/src/tabs crates/jetty-ui/src/app/chrome.rs crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/overview docs/user`),
      then `git rebase main` and re-read each file both sides changed. Rebuild. Run `scripts/check.sh` and record every
      count ("Passed: N, Failed: 0" for the script tests and cargo) and the `jetty-ui` test count beside Task 1's.
- [ ] Write "## Ledger of rulings" into this file (base and rebased shas, gate counts, each ruling with reason and
      cost), commit `docs(plans): the tab bar and menu bar plan's ledger of rulings`.
- [ ] Land: `scripts/land.sh` from the worktree; record its `land: LANDED <sha> on main` line.
- [ ] Retire this plan in the same session (`docs/rules/process/specs-and-plans.md`, "Retiring"), on the same
      branch after landing: walk the plan section by section. Shipped behaviour already lives in `docs/user/` and the
      module docs (check each with a grep for a distinctive phrase); a ruling that reversed or narrowed a decision
      above is written where the behaviour is documented; every deferred or owner-pending item (an owner look at the
      bottom menu bar and the Longest tab slider, if no one has seen them; a fallback the ruling ledger left open)
      becomes a `gh issue create`, read back with `gh issue view`. Before the retiring commit, bring the owner each
      boundary set here without a ruling, once (the branch label inside the cap; the cap bounded by the bar; the
      wheel's plain-wheel-only and vertical-dominant rules), each with what Jetty does, what other terminals do,
      where each choice fails, and the recommendation. De-link: `git grep -n 2026-12-13-tab-bar-and-menu-bar` and fix
      each live hit. Delete this file; the commit message names it and the sha holding its last version
      (`docs(plans): retire the tab bar and menu bar plan`). Land with `scripts/land.sh` (docs-only, no gate).
- [ ] The spec retires only once all five of its plans have landed. Count them: live plans that name it
      (`git grep -l 2026-12-13-tabs-menus-and-full-settings-design main -- docs/superpowers/plans`) and retired ones
      (`git log main --diff-filter=D --name-only --format= -- docs/superpowers/plans`, each checked with
      `git show <sha>^:<path> | grep -c 2026-12-13-tabs-menus`). If this was the fifth, retire the spec by the same
      walk in the same commit; otherwise leave it and report which plans remain.
- [ ] Remove the worktree and the branch from the primary clone
      (`git -C ~/Solutions/jetty worktree remove ~/Solutions/jetty-tab-bar-and-menu-bar`,
      `git -C ~/Solutions/jetty branch -d plan/tab-bar-and-menu-bar`; never `--force`). Re-read `git status` in the
      primary clone before reporting.

## Ledger of rulings

Executed 2026-12-13 in `~/Solutions/jetty-tab-bar-and-menu-bar`, subagent-driven. Branch started at `6e3518c0`;
rebased onto `24aea4f2` (plan 3, small editors, landed first: merged `jetty-config` exports, catalogue imports and the
dialog controls' module doc) and then onto `953056e6` (docs only).

Gates (`scripts/check.sh`): at `6e3518c0` cargo Passed: 5538, Failed: 0 (37 ignored), scripts Passed: 232, Failed: 0,
`jetty-ui` tests listed: 1587. At the final code head (before the last doc-only commit and the docs-only rebase) cargo
Passed: 5654, Failed: 0 (37 ignored), scripts Passed: 232, Failed: 0; `jetty-ui` tests listed after the first rebase:
1669. `scripts/land.sh` gates the landed head again.

Rulings (deviation — reason — cost if wrong):

- R1: Tabs & Windows rows run `tabs.position`, Longest tab, Mouse wheel switches tabs, Menu bar position. — Tasks 5
  and 6 both said "after `tabs.max_width_px`"; tab rows stay together. — A row swap.
- R2: the controller ran Task 1's pre-flight itself. — Greps only. — None.
- R3: Task 2 also updated the shortcut-count assertion (43 → 41) and the `built_in_letters_are_pinned` snapshot. —
  Both follow from removing two menu entries. — None.
- R4: the title keeps a floor beside a branch label: at least `min(title_w, TAB_MAX_WIDTH_MIN − FIXED_W)` (42 points);
  the label gets the rest, and when not even "…" fits the label is dropped and the title takes the whole room. — The
  spec's "the low end still shows the markers and a few characters" binds over the plan's even split, which showed a
  lone "…" at 96 beside a long branch. — At the 96 minimum a long branch label is always dropped; one constant.
- R5/R7: the workspace switcher stays egui's `ComboBox`; its bottom-bar test pins only "inside the window". — The
  spec fixes the tab bar's drop-downs only "if they open off-screen"; its list covering the first tab's corner
  (32×12 points) happens at either bar position and already did on `main`. — The list covers the bottom menu bar's
  first titles while open.
- R6: title menus open with `Popup::menu(&response).align(TOP_START)` and an anchor reaching the bar's top (egui's own
  flip left the menu 6.3 points over the bar); in menu mode upward submenus align `RIGHT_END`; the upward list cap is
  the room above the entry. Known limit: a submenu opened by the mouse is placed by egui's `SubMenu`, which tries
  `RIGHT_START` against the window only, so one that fits below its entry covers the bottom strips. — egui's
  `SubMenu` takes no alignment. — Review Focus 3 ("above the bar") holds for menu mode and long lists only.
- R8/R10: the wheel keeps its in-flight picks (up to eight, no allocation) and takes the server's answers in order: an
  answer retires that pick and every earlier one, an answer to a dropped pick is counted off, and any other tab, a
  bar click or leaving the bar forgets them. — The plan's single pending pick lost notches and stepped back when
  answers trailed by more than a frame. — Residual: during a spin more than eight notches ahead of the server, a tab
  picked by a key with the pointer over the bar is read as a dropped pick's answer.
- R9: any sideways-dominant or modified wheel event in a frame drops the wheel's fraction. — A touchpad's sideways
  swipe must never switch tabs. — A diagonal touchpad scroll loses up to one notch's fraction (not tried on hardware).
- R11: in Wrap style every tab is capped at `last_width − GAP`. — The "+ ▾" buttons covered a lone long last tab's
  status marker; one cap keeps a tab's width independent of its row. — Wrap tabs on full rows are a little narrower
  than their row allows.
- R12: the Longest tab slider's rail is the bar's fill and its trail the quiet button fill. — egui's stock selection
  colour broke "quiet fills". — An owner look may want other greys.
- R13: the final review's "unreachable" Recently closed arm in `overview/card.rs` stays. — It is reached through the
  older build's rows in the status view; removing it took a gap away. — None (`main`'s behaviour).

Findings: the TOML integer `300` loads for `tabs.max_width_px`; `TabBarCache::area` is an `Option<Rect>` (egui's
`Rect` has no `Default`).
