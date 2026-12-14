# Pointer, Select Mode and Menus Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A lost release or a focus loss ends a selection drag as a release would (#150). Focus loss is read per event, in
order (#154). Select mode keeps the wheel from the program (#163). Ctrl+Right stops at the end of the text (#162). An
open menu closes when its window loses focus (#566). The rest of #154's and #39's test items, and
`ClientState.scratch_height` loses its public field (#39).

**Architecture:**
- `ClientApp::pointer` (`app/pointer.rs`) stops reading focus loss up front. A `WindowFocused(false)` arm in its event
  loop calls one `lose_pointer`: it releases every held press, ends every drag, and settles the selection the way
  `release` does. `PointerState::end_drags_but_selection` and its `ClientApp` twin go.
- `wheel_action` (`pointer/wheel.rs`) takes whether select mode is on in the terminal. With it on, the wheel scrolls
  the scrollback on the main screen and does nothing on the alternate screen.
- `word_right` (`select_mode/motion.rs`) lands on the last text cell at or after the cursor when no word follows.
- `frame_free_logic` (`app.rs`) calls a new `close_menus_on_focus_loss` (`app/menus.rs`) on a `WindowFocused(false)`
  event. It runs `egui::Popup::close_all` and closes the Overview's row menu. egui resets a closed menu's submenus a
  pass later (`MenuState::from_id`, egui 0.38 `containers/menu.rs:205`).
- `pointer_tests.rs` (1802 lines) splits into topic children first. Palette's score tests move out of
  `palette/tests.rs` (740 lines) before one is added.

**Tech Stack:** Rust 1.100, edition 2024; egui/eframe 0.38. No new dependency.

**Spec:** the issues.
- #150: "a selection drag keeps extending the selection as the pointer moves, until a real release"; "a press that was
  reported to a program … keeps sending button-held motion reports" (already done, see below). "Run the release path
  for the selection and send the program a release report."
- #154, open items: "A press and a focus loss in the same input pass … keeps the new drag … Check focus loss per event,
  in order." "The lost-release test for the scratch-terminal edge never moves the edge … Needs a recording client-state
  store." "No test pins the scrollbar draw order (tab panes' bars under the scratch terminal, its own bar over it)."
- #163: "a mouse-wheel scroll over a program that has mouse reporting on is still sent to the program instead of being
  handled by select mode."
- #162: "Ctrl+Right when no word follows moves the cursor to the bottom-right cell of the viewport. Windows Terminal
  stops at the end of the text."
- #566: "an open menu closes when its window loses focus … every popup that closes on a click outside it: the menu
  bar's menus, their submenus and context menus. A test should show a window losing focus closes an open menu."
- #39, open Tests items and one Code item: `second_claim_is_ignored` proves only the model guard;
  `source_leaving_cancels_the_drop` can pass without the cancel. The harness ignores every `Pace` write error. The detach
  test lacks a `shown == true` pre-assert, and the refusal tests compare counts. The DP's unreachable-state guard relies
  on the final filter. `handle_keys`'s palette repeat guard has no test. The dripped-Attach test's timing margin.
  `ClientState.scratch_height` is a public field (a bypassable clamp).

**Binding:** `docs/engineering/standards.md` §1.3 (file size), §2, §3.

## Already done (close or trim at landing)

- **#150, the reported-press half:** 5164acc8 "each reported mouse press gets its release". `release_lost_presses`
  (`app/pointer/report.rs:56-68`) releases every held press on focus loss or cover, and each press whose button is up
  with no release. Tests: `a_held_press_whose_release_is_lost_is_released_at_its_last_cell` and
  `a_held_press_is_released_when_focus_is_lost` (`pointer_tests.rs:1540,1554`).
- **#154, item 1:** `for_test` builds through `from_parts` (`app/test_support.rs:100`). The recording store item 3 asks for
  exists too: `SavesTo` and `saves_to_channel` (`app/test_support/fakes.rs:216-236`). Only the test is missing.
- **#39, already fixed:**
  - `quit_all`-with-scratch test (jetty-core `lifecycle/scratch.rs:312`).
  - Exact-score test (`palette/tests.rs:250`).
  - `StoreError` doc; shared JSON skeleton (`jetty-persist/src/versioned.rs`); stale `*.tmp` cleanup.
  - `listener` matches `Attach` once: `git grep -n 'ClientMsg::Attach' crates/jetty-server/src/listener*` gives only
    `listener/handshake.rs:102`.
  - `action_label`: the only one left is `overview/row_text.rs:321`, a different table.
  - The `ClientApp` glue: the `test_support` harness now tests it. Click focus:
    `a_pane_pressed_in_the_first_frame_after_a_dialog_closes_takes_the_keyboard`. The scratch keyboard:
    `commit_goes_to_the_scratch_terminal_when_it_has_the_keyboard`, and `key_target_follows_scratch` (`scratch.rs:129`).
    New Window: `app/command.rs:657`. Notices: `app/notice.rs` tests.
  - The 9c75961 bisect note is history: obsolete.
- **Left open on #39** (not this plan):
  - the tab drag's `any_released` (`tabs/drag.rs`, tab-bar-feedback's);
  - the activation-token slot;
  - the handshake deadline in `SharedStream` (`jetty-server/src/client.rs:130-134`);
  - idle RSS (#404);
  - the palette contrast (#570).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How a selection drag ends without its release | Lost release and focus loss leave it on (`app/pointer.rs:59-68`). A dialog or the Overview ends it silently (`:54-57`): the selection stays, unoffered. | Every end but select mode's takeover settles it as `release` does. A drag is offered as PRIMARY; an empty click is cleared; a pending word span offers on its answer (`app/session.rs:254-258`). | The selection follows a buttonless pointer (#150). Or a visible selection is never PRIMARY. |
| When a focus loss counts | Once per pass, before the events (`app/pointer.rs:48-53`). | Per event, in order. A press before it ends; a press after it in the same pass starts its drag (the button is down). | `[press, WindowFocused(false)]` keeps the drag (#154). |
| The wheel while select mode is on in that terminal | `wheel_action` ignores the mode: reported, or sent as alternate-scroll steps. | It never reaches the program. The main screen scrolls the scrollback; the alternate screen does nothing, even with reporting off. Select mode in another terminal changes nothing here. | Alternate-scroll arrow keys move the program's text under select mode and drop its selection. |
| Ctrl+Right with no word after | The viewport's last cell (`motion.rs:147-164`). | The last cell holding text at or after the cursor, in the viewport, never a wide character's spacer; the cursor stays when there is none. That is "the end of the text" (#162). With Shift it selects through the last character. | Staying put makes Ctrl+Shift+Right unable to reach the end of a trailing word. |
| What closes on focus loss, and on what signal | Only menu mode ends (`end_stale_mode`, `app/modes.rs:117-123`). | A `WindowFocused(false)` event closes every egui popup (`Popup::close_all`: bar menus, submenus, context menus, the tab bar's lists, dialog drop-downs) and the Overview's row menu. The Overview stays open. The event, not the `!focused` state. | On the state, a menu opened by the click that focuses the window closes if focus arrives a pass late. |
| `scratch_height` | `pub` field (`jetty-core/src/client_state.rs:47`). | A private field with `pub fn scratch_height(&self) -> f32`; `with_scratch_height` stays the only writer. The two struct literals that use `..ClientState::default()` (`jetty-persist/src/client_state/tests.rs:99,129`) become assignments. | The clamp stays bypassable. |
| Which `Pace` write errors the harness forgives | All (`jetty-server/tests/common/mod.rs:622`). | `BrokenPipe` and `ConnectionReset` (a refused attach closed the socket). Any other error panics with its kind. | A real write failure stays silent. |

No decision here is the owner's alone.

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh pointer-select` (`~/Solutions/jetty-pointer-select`, branch
  `plan/pointer-select`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit; report its counts ("Passed: N, Failed: 0").
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`fix(jetty-ui): …`). Stage by path. Every commit carries `Refs #N` for each issue
  it serves.
- Moved tests keep their names and assertions. A split keeps the test count per module path (Task 0 records it).
- **Shared files, edits additive:**
  - `crates/jetty-ui/src/app.rs`: one call in `frame_free_logic`.
  - `crates/jetty-ui/src/app/panes.rs:258`: one getter call. renderer-opacity may touch `panes.rs`.
  - `crates/jetty-server/tests/common/mod.rs`: the `Pace` write.
- **Untouched**, at every task, `git diff main...HEAD --` these prints nothing:
  - gate-health and bench-tooling: `scripts crates/jetty-config`.
  - crash-survival, tray-dbus and status-notify: `apps crates/jetty-server/src/run.rs crates/jetty-server/src/router/panics.rs
    crates/jetty-server/src/router/restore.rs crates/jetty-server/src/router/restore crates/jetty-server/src/router/terminals.rs
    crates/jetty-server/src/router/terminals crates/jetty-server/src/router/layout.rs crates/jetty-server/src/router/launch.rs
    crates/jetty-server/src/layout_saver.rs crates/jetty-server/src/router/status.rs crates/jetty-server/src/router/status
    crates/jetty-server/src/damage crates/jetty-server/src/helper.rs`.
  - status-notify: `crates/jetty-core/src/status.rs crates/jetty-core/src/notify.rs`.
  - vt-handoff, context-host, renderer-opacity, tray-dbus and key-handling: `crates/jetty-vt crates/jetty-term
    crates/jetty-context crates/jetty-render crates/jetty-tray crates/jetty-dbus crates/jetty-platform tools`.
  - key-handling: `crates/jetty-ui/src/shortcuts.rs crates/jetty-ui/src/shortcuts crates/jetty-ui/src/input_router.rs
    crates/jetty-ui/src/input_router`.
  - tab-bar-feedback: `crates/jetty-ui/src/app/activity.rs crates/jetty-ui/src/app/chrome.rs
    crates/jetty-ui/src/app/overview_look_tests.rs crates/jetty-ui/src/app/windows.rs crates/jetty-ui/src/chrome.rs
    crates/jetty-ui/src/chrome crates/jetty-ui/src/elide.rs crates/jetty-ui/src/new_button.rs
    crates/jetty-ui/src/overview/card.rs crates/jetty-ui/src/overview/rows crates/jetty-ui/src/tab_drag.rs
    crates/jetty-ui/src/tabs.rs crates/jetty-ui/src/tabs crates/jetty-ui/src/workspaces.rs docs/adr docs/user`.
  - settings-profiles-editor: `crates/jetty-ui/src/app/settings_dialog.rs crates/jetty-ui/src/app/settings_dialog
    crates/jetty-ui/src/settings_dialog.rs crates/jetty-ui/src/settings_dialog crates/jetty-ui/src/settings_state
    apps/server/src/hook docs/engineering`.
- Standards:
  - no `unwrap`/`expect` outside tests;
  - no sleep as synchronisation in a test (Task 9's drip sleeps are the scenario's pace, as today);
  - nothing blocks the render loop.
- Keep a ledger of rulings (deviation, reason, cost if wrong). The closing task writes it into this file as
  "## Ledger of rulings".

## Review Focus

1. **A real focus switch with a menu open** (the #566 repro on KWin Wayland, and on X11). The tests feed
   `WindowFocused(false)`; whether eframe sends it on every compositor is the owner's hand check, NOT MEASURED here.
2. **A press and a focus loss in one pass, in either order.** Task 2's `focus_loss_is_read_in_order_with_the_presses`.
3. **A double-click held when focus is lost, before its word span arrives.** The span's answer offers it once.
   Task 2's `a_word_drag_cut_by_a_focus_loss_is_offered_when_its_span_arrives`.
4. **Select mode in one terminal, a wheel over another that reports.** That program still gets it. Task 4's test.
5. **A wide character or punctuation at the end of the text** under Ctrl+Right. Task 5's test.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts and
      `cargo test -p jetty-ui --lib app::pointer_tests 2>&1 | grep 'test result'` in the ledger. Do the same for
      `palette::tests`.
- [ ] `git log --oneline aba7ddb1..main --` over this plan's files (the closing task's list). Read each change against
      the tasks and record a ruling.
- [ ] Re-locate every cited line:
      - `grep -n 'focus_lost\|end_drags_but_selection\|fn release\b\|fn wheel\b' crates/jetty-ui/src/app/pointer.rs crates/jetty-ui/src/app/drags.rs crates/jetty-ui/src/pointer.rs`
      - `grep -n 'fn word_right' crates/jetty-ui/src/select_mode/motion.rs`
      - `grep -n 'fn frame_free_logic' crates/jetty-ui/src/app.rs`
      - `grep -n 'fn close_menu' crates/jetty-ui/src/overview/overlay.rs`
      - `grep -n 'far = \|filter(|&s|' crates/jetty-ui/src/palette.rs`
      - `grep -n 'Pace' crates/jetty-server/tests/common/mod.rs`

      Record what moved.

## Task 1: `pointer_tests.rs` splits by topic

- **Files:** Modify `crates/jetty-ui/src/app/pointer_tests.rs`. Create `crates/jetty-ui/src/app/pointer_tests/{presses,drags,lost,reports,selection}.rs`.
- **Requirement:** A pure move.
  - The root keeps the shared helpers (`stacked_with_panel` to `is_mouse_press`, `terminal_2_reports`, `is_mouse_move`,
    `Report`/`reports`, `all_report`, `hold_over_2`, `cell_point`), now `pub(super)`, and the `mod` lines.
  - `presses`: what a press reaches, the first frame after a dialog closes, menu mode over the Overview.
  - `drags`: drags that save, follow and end with their tab, terminal, bar, dialog or Overview.
  - `lost`: lost releases and focus loss, for drags and held presses.
  - `reports`: mouse reports and the row-and-column test.
  - `selection`: clicks, words, block selection.
  - Every file stays under 400 lines.
- [ ] Move. The per-module test count sums to Task 0's. Untouched check, `scripts/check.sh`. Commit:
      `refactor(jetty-ui): the pointer tests split by topic` (`Refs #154`).

## Task 2: A focus loss or a lost release ends the selection drag as a release would

- **Files:** Modify `crates/jetty-ui/src/app/pointer.rs`, `app/pointer/report.rs` (doc of `release_lost_presses`),
  `app/drags.rs`, `src/pointer.rs`, `app/pointer_tests/lost.rs`.
- **Interfaces:**
  - Removed: `PointerState::end_drags_but_selection`, its unit test `a_focus_loss_ends_every_drag_but_the_selections`,
    and `ClientApp::end_drags_but_selection`.
  - `fn settle_selection(&mut self, at: Option<(Pos2, LayerId)>)` in `app/pointer.rs`. It is `release`'s selection
    block, moved. With `at` `None` it skips the link lookup after an empty click.
  - `fn end_drags_as_released(&mut self)`: `end_drags()`, then `settle_selection(None)` if a selection drag ended. Used
    for the cover (`:54-57`) and the lost release (`:63-68`, which also clears `link_press`).
  - `fn lose_pointer(&mut self, mods: Modifiers)`: releases every held press (`release_lost_presses` with `all`), runs
    `end_drags_as_released`, and clears `link_press`. It is called from a new `Event::WindowFocused(false)` arm in
    `pointer`'s loop. The up-front `focus_lost` goes.
  - Docs: `pointer.rs:6-8` loses "a focus loss leaves the selection drag on". `end_drags`'s doc names the lost release
    and the focus loss.
- **Tests (`lost.rs`):**
  - The pinning test `after_a_focus_loss_mid_selection_a_move_with_no_button_extends_it` (`pointer_tests.rs:315`) is
    rewritten as `after_a_focus_loss_mid_selection_the_drag_ends_as_a_release_would`, keeping its state. After the
    `WindowFocused(false)` frame:
    - `selection_drag() == None`;
    - exactly one `ClientMsg::SelectRange { term: term(2), .. }` was sent;
    - the selection's range is still `before`.

    After `lose_release` and an idle frame, a move with no button leaves the range at `before`. A press on `grab`
    starts a separator drag with `selection_drag() == None`.
  - `a_lost_release_mid_selection_ends_the_drag_as_a_release_would`: the same state, `lose_release(p)` with no
    focus loss, then the same assertions.
  - Adversarial: a click with no move whose release is lost. The selection is `None` and no `SelectRange` is sent.
  - Adversarial: `a_word_drag_cut_by_a_focus_loss_is_offered_when_its_span_arrives`. State from
    `double_click_held(&mut app, 6)`. The focus loss sends no `SelectRange`. `deliver(word_span(request, 4, 10))`
    then sends one, for offsets 4 to 10.
  - `focus_loss_is_read_in_order_with_the_presses` (#154):
    - `[press on grab, WindowFocused(false)]` in one frame: no separator drag.
    - `[press on term 2, WindowFocused(false)]`: no selection drag.
    - With `terminal_2_reports`, `[press over 2, WindowFocused(false)]` reports Press then Release, and
      `!holds_press()`.
    - `[WindowFocused(false), press on grab]`: the separator drag is on.
  - A dialog opened mid-drag: open About after a press-and-move on term 2. The next frame ends the drag and sends one
    `SelectRange` (the cover case).
- [ ] Write the tests. Run `cargo test -p jetty-ui --lib app::pointer_tests::lost`: the new ones fail on today's code.
      Record which assertion fails.
- [ ] Implement. All pass. Untouched check, `scripts/check.sh`. Commit:
      `fix(jetty-ui): a lost release or a focus loss ends a selection drag as its release would` (`Refs #150`,
      `Refs #154`).

## Task 3: The scratch edge's forced end saves, and the scrollbars' draw order is pinned

- **Files:** Modify `crates/jetty-ui/src/app/pointer_tests/lost.rs`, `crates/jetty-ui/src/app/scrollbar.rs` (tests).
- **Tests:**
  - `a_lost_release_ends_the_scratch_edge_drag_and_saves_once`, extending `a_lost_release_ends_the_scratch_edge_drag`:
    - `saves_to_channel()` first;
    - move the edge 60 points down before `lose_release`;
    - `saved_states` holds one state, with the dragged height;
    - a later move and release save nothing more.

    Break: drop `edge_drag_ended` from `finish_drags` (`app/drags.rs:53-55`).
  - `the_scratch_terminal_covers_the_tab_bars_and_draws_its_own_over_its_fill`. State:
    - `side_by_side`'s split, shown `with_scratch(.., term(9))`;
    - terminal 1 scrolled back to its oldest line (`term_view(80, 24, 100, 100)`), so its thumb is at the top, under
      the scratch terminal;
    - terminal 9 with scrollback, scrolled back (`term_view(80, 10, 100, 5)`);
    - `settle()`.

    In one `frame`'s `shapes`, find terminal 1's thumb, the scratch fill (`scratch_pane().outer`) and terminal 9's
    thumb. Their indices rise in that order. Assert first that terminal 1's thumb intersects the fill, so the order
    matters. Break: swap `draw_tab_scrollbars` and `draw_scratch` in `pane_overlays` (`app/panes.rs:171-174`).
- [ ] Write both. Each passes; show each failing against its break, then revert. Untouched check,
      `scripts/check.sh`. Commit: `test(jetty-ui): a forced scratch-edge end saves once, and the scrollbars' draw order`
      (`Refs #154`).

## Task 4: Select mode keeps the wheel from the program

- **Files:** Modify `crates/jetty-ui/src/pointer/wheel.rs`, `crates/jetty-ui/src/app/pointer.rs`,
  `app/pointer_tests/reports.rs`.
- **Interfaces:** `pub fn wheel_action(modes: Modes, shift: bool, select_mode: bool, notches: i32) -> Option<WheelAction>`.
  With `select_mode`: `Scroll(notches * LINES_PER_NOTCH)` on the main screen, `None` on the alternate screen. Zero
  notches give `None`. The doc states the rule. `ClientApp::wheel` passes
  `self.mode.select().is_some_and(|m| m.term == term)`.
- **Tests:**
  - In `wheel.rs`: `in_select_mode_the_wheel_never_reaches_the_program`. For each `MouseMode` (`Off`, `Click`, `Motion`)
    and Shift up and down:
    - main screen: `Scroll(±3)`;
    - alternate screen: `None`;
    - 0 notches: `None`.
  - In `reports.rs`: `a_wheel_in_select_mode_scrolls_instead_of_reaching_the_program`. State:
    - `stacked_with_panel`, `all_report`;
    - terminal 1 at `term_view(80, 24, 100, 0)`;
    - `enter_select_mode(term(1))`.

    `[PointerMoved(over 1), MouseWheel Line +1]` (built as
    `pointer_input_under_menu_mode_over_the_overview_reaches_no_terminal` builds it) sends
    `Scroll { term: term(1), delta: 3 }` and no `ClientMsg::Mouse`. Adversarial cases:
    - terminal 1 on the alternate screen (`modes.alt_screen = true`, both with reporting and with `MouseMode::Off`):
      nothing is sent;
    - the same wheel over terminal 2: reported to terminal 2, as today.
- [ ] Write the tests: they fail to compile, then fail. Implement; they pass. Untouched check, `scripts/check.sh`.
      Commit: `fix(jetty-ui): in select mode the wheel scrolls and never reaches the program` (`Refs #163`).

## Task 5: Ctrl+Right stops at the end of the text

- **Files:** Modify `crates/jetty-ui/src/select_mode/motion.rs`. In `crates/jetty-ui/src/select_mode.rs`, change only
  the visibility of the test fixture (`COLS`, `p`, `cells`, `Fixture` with `new`, `view` and its `cells` field become
  `pub(super)`).
- **Interfaces:** `word_right(v, at)` keeps its signature. When the scan finds no word start, it returns the last cell
  at or after `at` whose text is not blank and is not a `wide_spacer`. With none, it returns `at`. The doc says so.
- **Tests:** a new `#[cfg(test)] mod tests` in `motion.rs`. `ctrl_right_with_no_word_after_stops_at_the_end_of_the_text`
  calls `along_row(Motion::WordRight, at, &f.view())` on a 3-row `Fixture`:
  - `["ab cd", "", ""]`, at (0,3): (0,4), not (2,9);
  - at (0,4): stays;
  - at (0,7), past the text: stays;
  - `["ab ;;", "", ""]`, at (0,0): (0,4) (punctuation counts as text);
  - `["ab", "", "  x"]`, at (0,0): (2,2), a word found across rows, as today;
  - a wide character last (`"ab 漢"`, its spacer at col 4 marked `wide_spacer` with empty text), from (0,3): (0,3),
    never the spacer.
- [ ] Write the test; it fails on the first case. Implement. Run `cargo test -p jetty-ui --lib select_mode`: every
      existing word test still passes. Untouched check, `scripts/check.sh`. Commit:
      `fix(jetty-ui): select mode's Ctrl+Right stops at the end of the text` (`Refs #162`).

## Task 6: An open menu closes when its window loses focus

- **Files:**
  - Modify `crates/jetty-ui/src/app/menus.rs`: the method; `#[cfg(test)] mod focus_tests;`; `two_tabs`, `menu_frame`,
    `entry_at` and `click` become `pub(super)`.
  - Modify `crates/jetty-ui/src/app.rs`: one call.
  - Modify `crates/jetty-ui/src/overview/overlay.rs`: `close_menu` becomes `pub(crate)`.
  - Create `crates/jetty-ui/src/app/menus/focus_tests.rs`.
- **Interfaces:** `pub(super) fn close_menus_on_focus_loss(&mut self, ctx: &egui::Context)`. If this pass's events hold
  `WindowFocused(false)`, it calls `egui::Popup::close_all(ctx)` and closes the Overview's row menu (`close_menu`). It
  is called in `frame_free_logic` after `report_window_focus`, so it runs before anything is drawn.
- **Tests (`focus_tests.rs`):** `a_focus_loss_closes_every_open_menu`. Each case opens the menu with the mouse and
  checks `Popup::is_any_open` and an entry drawn. Then a frame of `[WindowFocused(false)]`: nothing is open and the
  entry is not drawn. Then an idle focused frame: still closed. The cases:
  - Edit from the bar (`two_tabs`, `install_fonts`, `click(entry_at(out, "Edit"))`, as
    `a_menu_click_that_begins_a_mode_over_a_preedit_takes_the_keys` does);
  - Tab ▸ Tab Position, a submenu opened by its entry;
  - a pane's right-click menu (Secondary press and release over terminal 1, which does not report). Its entry is one
    of `menus/context.rs`'s `PANE_MENU` labels.

  Adversarial cases:
  - the same frame without the event keeps each menu open (the control);
  - `with_overview` (`overview_tests.rs:292`, already `pub(super)`) with its row menu open by Ctrl+Enter, as
    `a_click_outside_the_sheet_closes_an_open_row_menu_first` does. The focus loss closes the row menu and the Overview
    stays;
  - `FrameIn::idle().focused(false)` with no event closes nothing (the signal is the event).
- [ ] Write the tests; they fail. Implement. All pass; `app::menus` tests unchanged. Untouched check,
      `scripts/check.sh`. Commit: `fix(jetty-ui): an open menu closes when its window loses focus` (`Refs #566`).

## Task 7: The palette's repeat guard and DP guard

- **Files:** Modify `crates/jetty-ui/src/app/key_text_tests.rs`, `crates/jetty-ui/src/palette.rs`,
  `crates/jetty-ui/src/palette/tests.rs`. Create `crates/jetty-ui/src/palette/score_tests.rs`.
- **Requirement:**
  - The tests that call only `score` move from `palette/tests.rs` to `score_tests.rs` (`#[cfg(test)] mod score_tests;`).
  - In `score_chars`, `far` takes only reachable origins (`prev[j - 2] > NONE`), and the final filter is `s > NONE`.
- **Tests:**
  - `score_tests.rs`: `an_unreachable_origin_never_scores`. `score("ab", "xxx b")`, `score("ab", "xxxxxxxx b")` and
    `score("abc", "xx b c")` are `None`. `exact_scores_follow_the_rules` is unchanged. Break: drop the reachability
    check from `far`; the first case returns `Some(..)`.
  - `key_text_tests.rs`: `holding_the_chord_that_closed_the_palette_does_not_reopen_it`. State:
    `app_with("alt+p", Action::CommandPalette)`, the chord pressed in one frame (open), pressed again in the next
    (closed), then two frames of its repeats (`key_event(Key::P, true, true, Modifiers::ALT)`). The dialog is closed.
    Break: drop `Action::CommandPalette` from the guard at `app/keys.rs:130-137`, then revert (`keys.rs` is not
    otherwise edited). Add the case to the module doc's list.
- [ ] Move, then write both tests and the guard change. Show each break, then revert it. Counts per module path are
      Task 0's plus the new tests. Untouched check, `scripts/check.sh`. Commit:
      `test(jetty-ui): the palette's repeat guard and its unreachable DP states` (`Refs #39`).

## Task 8: `scratch_height` is read through its clamp; core test gaps

- **Files:**
  - Modify `crates/jetty-core/src/client_state.rs`, `crates/jetty-core/src/lifecycle/scratch.rs` and
    `crates/jetty-core/src/lifecycle/windows.rs` (tests).
  - Modify `crates/jetty-persist/src/client_state.rs` and `crates/jetty-persist/src/client_state/tests.rs`.
  - Modify the jetty-ui reads: `app/scratch.rs`, `app/panes.rs:258`, `app/client_state.rs`, `app/session_tests.rs`,
    `src/scratch.rs`, and Task 3's test.
- **Interfaces:** `scratch_height` becomes private. `pub fn scratch_height(&self) -> f32` (`#[must_use]`) is added.
  `mirror/layout.rs`'s `scratch_height` is another struct's field: leave it.
- **Tests:**
  - `scratch_height_is_clamped_and_sanitized` reads through the getter. It fails to compile first.
  - `detach_hides_the_scratch_and_keeps_it_running` (`lifecycle/scratch.rs:182`) asserts
    `scratch_of(&m, ws) == Some(Scratch { terminal: s, shown: true })` before the detach. Break: start the first
    toggle's scratch hidden.
  - `move_to_same_or_unknown_workspace_is_refused` (`lifecycle/windows.rs:290`) clones workspaces `a`, `b` and `c`
    before the three refusals, then asserts each equal afterwards, plus `m.workspaces().count()` unchanged. The count
    asserts go. Break: in `move_tab_to_workspace`, change the source's `active_tab` before the guard that refuses an
    unknown `to`. The count asserts pass under it; the new ones fail.
- [ ] `git grep -n '\.scratch_height\b' -- crates apps tests` lists only getter calls and `mirror`'s field.
      `scripts/check.sh`. Untouched check. Commit:
      `refactor(jetty-core): the scratch height is read through its clamp; tighter model tests` (`Refs #39`).

## Task 9: The server's window-drop tests and harness

- **Files:** Modify `crates/jetty-server/src/router/windows/tests.rs`, `crates/jetty-server/tests/common/mod.rs`,
  `crates/jetty-server/tests/security.rs`.
- **Tests and harness:**
  - `second_claim_is_ignored`: right after window 2's claim, `h.r.tab_drop.deadline().is_none()` (the router consumed
    the offer). After window 3's claim, `h.sent(3)` holds no `WorkspaceView` with the tab. Break: make `TabDrop::claim`
    keep the offer.
  - `source_leaving_cancels_the_drop`: right after the `Detach`, `h.r.tab_drop.deadline().is_none()`. Today the claim
    fails at `workspace_of(from)` with or without the cancel. Break: empty `cancel_drop_from` (`windows.rs:179-181`).
  - `tests/common/mod.rs:622`: the `Pace` result is matched. `Ok`, `BrokenPipe` and `ConnectionReset` pass; anything
    else panics with its kind. Break: forgive nothing; a refused-attach test (`grep -ln 'refus' crates/jetty-server/tests`)
    panics with `BrokenPipe`. Revert.
  - `attach_dripped_past_the_deadline_is_dropped`: drip until the write fails, at `limit / 20` a step, for at most
    `5 * limit`. The Attach is padded (a long `ClientEnv` field, e.g. `display`) to more than 100 bytes, so the drip
    never runs out first. Asserts: it closed mid-drip, at or after `limit`. A healthy run still takes about one limit,
    and the margin grows from half a limit to four. Break: a cap of `limit / 2`; the test fails "kept open". Revert.
- [ ] Write; run `cargo test -p jetty-server --lib router::windows` and `cargo test -p jetty-server --test security`.
      Show each break. Untouched check, `scripts/check.sh`. Commit:
      `test(jetty-server): the drop tests pin the router, and the harness forgives only a closed socket` (`Refs #39`).

## Task 10: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --` over:
      - `crates/jetty-ui/src/app crates/jetty-ui/src/app.rs crates/jetty-ui/src/pointer.rs crates/jetty-ui/src/pointer`;
      - `crates/jetty-ui/src/select_mode.rs crates/jetty-ui/src/select_mode crates/jetty-ui/src/palette.rs`;
      - `crates/jetty-ui/src/palette crates/jetty-ui/src/overview/overlay.rs crates/jetty-ui/src/scratch.rs`;
      - `crates/jetty-core/src/client_state.rs crates/jetty-core/src/lifecycle crates/jetty-persist/src/client_state.rs`;
      - `crates/jetty-persist/src/client_state crates/jetty-server/src/router/windows crates/jetty-server/tests`.

      Re-read each change against this plan's code, and look for another wave-1 plan in the same files (the shared
      three above). Rebuild; `scripts/check.sh` with every count; the Untouched check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling. Commit
      `docs(plans): the pointer-select plan's ledger of rulings`.
- [ ] Land: `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] Close each fixed issue with `gh issue close N --comment "landed in <sha>: <one line>"`:
      - #150: both halves; the press half is 5164acc8;
      - #154;
      - #163;
      - #162;
      - #566: name the owner's hand check from Review Focus 1.
- [ ] Comment on #39 with the sha:
      - what landed (Tasks 7–9);
      - what this plan found already fixed (the list above);
      - what stays open (the "Left open" list).
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section:
      - Review Focus 1 becomes an issue if the owner has not run it;
      - the decisions table's rules go into the module docs Tasks 2, 4, 5 and 6 edit; grep each one back;
      - `git grep -n 2026-12-14-pointer-select` de-links;
      - delete the file; the commit names the sha that holds it.

      Land the retirement with `scripts/land.sh`.
- [ ] Remove the worktree and the `plan/pointer-select` branch. Report the ledger, the counts, and Review Focus 1
      marked NOT MEASURED.

## Ledger of rulings

- **Base:** 77d49795; rebased onto bc2a9190 before landing. Executed subagent-driven, one implementer and one review per
  task, then a whole-branch review and one fix wave.
- **Task 0 counts:** `scripts/check.sh` green at 77d49795, Passed: 6176, Failed: 0 (40 ignored); `app::pointer_tests` 60;
  `palette::tests` 28. Every cited line re-located; none moved materially (the keys guard is at `:129-137`).
  `jetty-persist/src/client_state.rs:115` also read the field, and Task 8 covered it.
- **Commits since aba7ddb1 over this plan's files:** only jetty-core `lifecycle/restore*` and UI files that no task
  edits. Ruling: no task was affected. Cost if wrong: a rebase conflict, which did not happen.
- **Ruling A (Task 1):** a helper that two or more children use lives in the root as `pub(super)`, and a single-use helper
  moves with its child. `double_click_held`, `word_span` and `selected_offsets` stayed in the root for Task 2. Cost if
  wrong: a later helper move.
- **Ruling B (Task 1):** a topic over 400 lines splits into sibling files; no test is trimmed. This gave
  `presses_overview`, `drags_end` and `lost_held`. Cost if wrong: extra files.
- **Ruling C (Task 2):** the selection tests went into a new `lost_selection.rs`, so `lost.rs` stays under 400 lines.
- **Ruling D (Task 3):** the draw-order test went into `app/scrollbar/draw_order_tests.rs` (`scrollbar.rs` was 379 lines).
- **Task 2 findings:**
  - egui 0.38's `WindowFocused(false)` clears only keys and modifiers; `primary_down` stays true. That is why the four
    orderings hold.
  - Sub-cases 2 and 3 of `focus_loss_is_read_in_order_with_the_presses` were not shown failing on their own: the
    test stops at sub-case 1. Ruling: they fail by construction on the old code, because the up-front check ran before
    the press. Cost if wrong: one sub-case adds nothing.
- **Task 3:** the new scratch-edge test replaces `a_lost_release_ends_the_scratch_edge_drag`. It is that test, renamed and
  extended; the old assertions are a subset.
- **Task 4:** RED was shown by disabling the new branch, not by a compile failure.
- **Task 7:** only `exact_scores_follow_the_rules` calls `score` and nothing else, so only it moved to `score_tests.rs`.
  The final fix wave then split `palette/tests.rs` (726 lines) by subject into `tests`, `frame_tests` and `view_tests`.
- **Task 8:** the `move_tab_to_workspace` break sets `active_tab = 0`, because `len - 1` was already the active tab.
  The final fix wave added the plan's `workspaces().count()` assert.
- **Final review:** with fixes; no Critical or Important findings. The fix wave covered:
  - the count assert;
  - the menus doc: a same-pass click stays open, and the hidden-pass events;
  - `frame_free_logic`'s step list;
  - the wheel doc reflow;
  - the offered range checked against `before`;
  - a spacer with non-blank text, so the `!wide_spacer` guard is exercised;
  - `mod tests` made private again in `select_mode.rs`;
  - a note on the submenu check;
  - `menus.rs`'s tests moved to `menus/tests.rs` (495 lines, a pure move). Ruling: accepted for a test file. Cost if
    wrong: a later split.
- **Dropped per triage, judged harmless by two reviews:**
  - single-use helpers left in the pointer tests' root;
  - `lose_pointer`'s placeholder `down` array (`all` short-circuits it);
  - `src/pointer.rs` at 406 lines (it was 431);
  - the draw-order `drawn` helper takes the first matching rect;
  - the drip test's `eprintln!` and its cap order.
- **Follow-up, not this plan:** select mode does not keep pointer motion reports from a reporting program. That is
  outside #163's text and became an issue.
- **NOT MEASURED:** Review Focus 1, a real compositor focus switch with a menu open (KWin Wayland, X11). It is the
  owner's hand check.
