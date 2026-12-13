# UI Structure Pass Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Every `jetty-ui` test drives the pointer through the window's one frame entry; the names plan 17 left
follow the crate's model-and-glue rule; and every window file is under about 400 non-test lines, or says why not.

**Architecture:**
- **One way to drive input.** The pointer helpers in `app/test_support.rs` (`press_at`, `move_to`, `release_at`,
  `hover_with` and the rest) run `ClientApp::frame(FrameIn …)` instead of a `pointer` step of their own. `feed` and
  `feed_after` are deleted. Positions come from the layout the frame drew. Then `handle_keys`'s `take_interrupt` guard
  is dropped, or its comment names the case that still needs it.
- **Names follow the rule** in `crates/jetty-ui/src/lib.rs`: `src/x.rs` is a model, pure and tested alone;
  `src/app/x.rs` is its glue. The pure types still under `app/` move to `src/`. The glue files take their model's
  name, so the `_view` suffix goes. `WindowSettings` stops sharing a name with `jetty_config::WindowSettings`. Each of
  the five meanings of "focus" gets one word, and `lib.rs` writes the vocabulary down.
- **Splits are moves.** Each file on #458's list is cut where its types and its glue already separate. Each new file
  is under about 400 non-test lines. No test body changes beyond paths. The source scans in `src/layering.rs` keep
  passing: the field ratchet (each `ClientApp` field has one writer file), the hook scan, the I/O scan and the
  module-docs scan.
- **Not changed:** what any key, click or message does; the wire; `jetty-render` (its `PaneFocus` keeps its name);
  `src/overview/` beyond the names Task 5 applies and Task 14's cuts; the rulings the two predecessor plans recorded.

**Tech Stack:** Rust 1.100, edition 2024; eframe/egui 0.38. No new dependency.

**Spec:** issues #437, #457, #458. Read each with `gh issue view <n> --comments`; the issue wins where this plan is
silent. Context: plan 17's file `docs/superpowers/plans/2026-12-10-review-17-ui-app-split.md`, its "Ledger of
rulings" (T9-b left `feed` behind; the last bullets list the files kept past 400 lines). **Binding:**
`docs/engineering/standards.md` §1.1, §1.3 (a file over ~400 lines is reviewed for a split), §3; ADR-0006
(vocabulary).

**Runs after** plan 18 (`2026-12-10-review-18-ui-overview.md`: rewrites `src/overview/`, `app/overview.rs`,
`search.rs`, and moves `WindowTarget` out of `app.rs`) **and** `2026-12-12-ui-loose-ends.md` (touches
`window_settings`, `settings_view`, the IME gate, `link_worker`, `test_events`, `layering`). Both move code that this
plan names. Task 0 stops unless both have landed, then measures every size and finds every name again. Every line
count and path below is as of `e2722e68`, and is a candidate for Task 0 to check.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Where a pointer test's positions come from (#437) | `show` lays the panes out over the whole `AREA` (1200×800) with no chrome. `feed` runs `pointer` on a background layer with no widgets drawn. | The pointer runs inside a real frame. A test reads a position (`pane_rects`, `panel_rect`) after a frame has laid the window out, chrome and widgets included. A press that a widget now takes, where `feed` used to reach the pane, is real behaviour: it is pinned and goes in the ledger. | Keep `feed` for the 74 layout-bound tests: two ways to drive input, and those tests keep passing on a layout no window draws. |
| A release the window lost | `lose_release` runs an egui pass and skips the app. | It stays as it is: it models the loss itself and runs no `pointer` step, so it is not a second way to drive input. Its doc says the next helper call is the next frame. | Model the loss through `FrameIn`: no production path loses a release inside a frame, so the harness would need a hook. |
| The `*_view` file names (#457) | `activity_view`, `consent_view`, `held_view`, `name_view`, `paste_view`, `reopen_view`, `scrollbar_view`, `settings_view`, plus `view_settings` beside `settings_view`. | **No suffix.** A glue file takes its model's name: `app/activity.rs`, `app/consent.rs`, `app/reopen.rs`, `app/scrollbar.rs`, `app/settings_dialog.rs`. A dialog with no model of its own is `app/<x>_dialog.rs`: `held_dialog`, `name_dialog`, `paste_dialog`. `view_settings.rs` (menu-chosen settings) becomes `app/menu_settings.rs`. Where a glue file serves two models, it takes the name of the one it calls most, and the ledger records which. | Put `_view` on every glue file: a suffix on 40 files that says nothing the folder does not. Keep the mix: the rule in `lib.rs` stays false for eight files. |
| `app/menu_mode.rs` (#457) | Menu mode's routing and toggle, plus `window_facts`, `window_facts_for_pane` and `window_facts_for_tab` (what the window tells the command table). | It becomes `app/menus.rs`, the glue for `crate::menus`, whose model is `menus::mode`. The three `window_facts*` functions move to the command glue, because `WindowFacts` belongs to `crate::command`. For the same rule, `app/commands.rs` becomes `app/command.rs`. | Keep `menu_mode.rs` and write the reason in its doc: the name then follows the mode (`KeyMode::Menu`), not the rule. |
| What `crate::window_settings::WindowSettings` becomes (#457) | It shares a name with `jetty_config::WindowSettings`, the `[window]` section (`s.window.opacity`), which the same files read. | **`SettingsState`** in `src/settings_state.rs`. The field stays `ClientApp::settings`. It follows the crate's names for the window's state types (`PointerState`, `SelectionState`, `OverviewState`). If the loose-ends plan already renamed it, its name stands and this row is a ruling. | `EffectiveSettings`: reads well, but breaks the `*State` pattern. Keep the name and qualify every use: the clash stays in every reader's head. |
| The meanings of "focus" (#457, ADR-0006) | One word for five things: the tab's focused terminal, the keyboard's terminal, the OS window's focus, the focus reports sent to programs, and egui's widget focus (`ScratchUi::focus`, `RaiseUi::focus: FocusReport`, `ClientApp::focus: FocusState`, `terminal_focus_id`). | **One word each**, written into `lib.rs`. **Focus**, alone, means only the tab's focused terminal: the server's model, `TabView.focused`, the spec's word. **The keyboard** means the terminal that keystrokes go to (`key_target`). **Window focus** means the OS window is active. **Focus report** means what a program is told (`ClientMsg::FocusReport`). **Widget focus** means egui's. Task 5 has the list of renames. Wire names (`FocusReport`, `WindowFocused`) do not change. | Qualify only the field names: the method names (`click_focus`, `report_focus`, `lose_key_focus`) still mix three meanings. Write the vocabulary without renaming: the next reader still has to work out which focus each name means. |
| Where the pure models go (#457) | `ImeUi` (`app/ime.rs`), `FocusReport` (`app/raise.rs`), the banner's rules (`app/banner.rs`), `TokenWait` (`app/token_wait.rs`), `WindowLife` (`app/life.rs`). | `src/ime.rs` (beside `ImeState`); `src/focus_report.rs` (beside the focus-report state, as `WindowFocusReport`); `src/banner.rs`; `src/token_wait.rs`; `src/window_life.rs`. Each glue `impl ClientApp` stays where it is. Where glue reads or writes a model's field today (`self.ime.term`, `self.ime.draw`), that becomes a method. | Leave them and write the reason: the rule in `lib.rs` keeps five exceptions. |
| A file still past ~400 lines after its cut (#458) | Plan 17 recorded the reasons in its ledger only. | The reason goes in the file's module doc, as #458 allows. The expected case is `app.rs`: its module list (the module-docs scan) and the `ClientApp` struct (the field ratchet reads it there) may keep it near the line. | Force every file under the line: `ClientApp`'s fields would move to another file, and the ratchet's struct reader would have to follow them. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh ui-structure-pass`. Never commit on `main`. Never base work on
  an unlanded branch; Task 0 enforces the order above.
- TDD: show every new check failing once before you trust it. For a split, the failing check is the line count before
  the cut. The gate is `scripts/check.sh`. Report counts ("Passed: N, Failed: 0"), never "tests pass". If the keeper
  tests fail on a missing `target/debug/jetty-keeper.d`, that is #436: run `cargo build -p jetty-keeper-app` once and
  re-run.
- Use Conventional Commits scoped by crate (`test(jetty-ui): …`, `refactor(jetty-ui): …`) and stage by path. Task 2's
  commit says `Fixes #437`, Task 5's `Fixes #457` and Task 14's `Fixes #458`. The others say `Refs #<n>`.
- Keep a ledger of rulings: each deviation, the reason, the cost if wrong. At the end, write it into this file as
  "## Ledger of rulings", the way plan 17 did, and report it.
- **A restructuring.** No behaviour change beyond the decisions table. A user-visible difference found on the way is
  first pinned by a test of today's behaviour, then recorded as a ruling. A bug found becomes a new issue. From Task 3
  on, every task is a move, but for Task 14's two tidy-ups. A move changes no test body beyond paths (`use` lines,
  `super::` paths), and **leaves the test count unchanged**. Count with
  `cargo test -p jetty-ui -- --list 2>/dev/null | grep -c ': test$'` before and after. Only Tasks 1 and 2 change test
  bodies, in the ways they state.
- **The measure**, called `NONTEST` below: GNU awk. It prints a file's lines before its top-level
  `#[cfg(test)] mod … {`, or the whole file when it has none:
  `awk '/^#\[cfg\(test\)\]$/{h=FNR;next} h&&/^(pub(\(crate\))? )?mod [a-z_]+ *\{/{print h-1,FILENAME;d=1;nextfile} {h=0} ENDFILE{if(!d)print FNR,FILENAME;d=0}' <files> | sort -rn`.
  At `e2722e68` it gives `app.rs` 1229, matching #458's ~1230.
- **The scans** in `src/layering.rs` pass after every task (`cargo test -p jetty-ui layering`). A cut never gives a
  `ClientApp` field a second writer file. Where a field is written on both sides of a seam, move the seam, or put the
  write behind a method in the file that owns it. Three scan paths are hard-coded: the struct in `app.rs`, `fn reset`
  in `app/session.rs`, and the `HOOK_EXCEPTIONS` entry for `app/link_worker.rs`. Each changes only with the file it
  names, in the same commit. `lib.rs`'s and `app.rs`'s `//!` lists name every module (the module-docs scan); a parent
  module made by a split lists its children the same way.
- A model that leaves `app/` keeps its fields private, and its items become `pub(crate)`. A field never becomes
  `pub(crate)` to make a move compile: add a method.
- **Doc links.** `check.sh` does not build docs, so a moved item's intra-doc links break silently. At the end of each
  task, run `RUSTDOCFLAGS='-D warnings' cargo doc --locked -p jetty-ui --no-deps --document-private-items`. It must
  show no more warnings than Task 0 recorded.
- Standards: no `unwrap`/`expect` outside tests except documented invariants; `thiserror` in libraries; nothing
  blocks the render loop; no per-frame allocation added; no sleep as synchronisation in a test (wait on state: the
  frame entry, `settle`, channels with deadlines); ADR-0006 vocabulary.
- The reviewer of a move reads `git diff main...HEAD --color-moved=dimmed-zebra`: code that only moved shows dimmed.
- The closing task (Task 15): rebase onto `main` (look for other plans that touched the same files),
  `scripts/check.sh` green with counts, then the session lands itself with `scripts/land.sh`, comments on and closes
  the issues with the landed sha, and removes its worktree and branch.

## Review Focus

1. **A migrated pointer test that passes for the wrong reason.** Its press now lands on the tab bar, a panel or the
   scrollbar instead of the pane, and its only assertion is that nothing happened. *Task 1: each migrated test whose
   assertions are all absences gets one positive assertion that the press reached its target.*
2. **Click timing.** `feed` ran each frame one second after the last, and `feed_after(dt)` ran it `dt` after.
   `FrameIn::new` defaults to one second and `.after(dt)` replaces `feed_after`. A test that needed two single clicks,
   or a double click, must still get exactly that. *Task 1: the double-click tests in `pointer_tests.rs` run
   unchanged in meaning.*
3. **An interrupt asked for in a frame that never reaches `ime_output`.** If such a frame exists, dropping the guard
   lets a stale interrupt reach a later composition. *Task 2 finds out before it deletes, and pins the case it finds.*
4. **A moved model that the glue reached into.** `self.ime.term` is written from the glue today. The method that
   replaces the write must keep the order: the old terminal's overlay is removed before the new one is set. *Task 3:
   `app/ime_tests.rs` and the moved `ImeUi` tests, unchanged.*
5. **A rename that reaches the wire or the user.** A message name, a config key or UI copy must not change.
   *Task 5: `git diff main...HEAD -- crates/jetty-protocol crates/jetty-config docs/user` is empty.*

## Out of scope

- **Plan 18 and the loose-ends plan:** their rulings stand. A name of theirs that this plan would rename is a ruling,
  not a silent change.
- **Files past ~400 lines that #458 does not list.** At `e2722e68`: `tabs.rs`, `chrome.rs`, `links.rs`,
  `activity.rs`, `term_view.rs`, `mirror.rs`, `conn/mod.rs`, `panes.rs`, `tabs/drag.rs`, `window_settings.rs`,
  `app/activity_view.rs`, `app/settings_view.rs`, `app/settings_view/draw.rs`, `app/link_worker.rs`,
  `app/test_support.rs`, `layering.rs` and `menus/layout.rs` (404). Task 15 files one issue that lists those still
  past the line. (`search.rs` and the files under `src/overview/` are Task 14's.)
- `LaunchQueue` (`app/windows.rs`, under 400) stays: #457 does not list it. `RevealWait` moves only if Task 11's cut
  takes it.
- `jetty-render`'s `PaneFocus`: the renderer's own word for a dimmed pane, outside this crate.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts, the `jetty-ui` test
      count, and the `cargo doc` warning count in the ledger.
- [ ] **Stop unless both predecessors have landed.** Plan 18: `git grep -n 'struct LineField\|struct ListState'
      crates/jetty-ui/src` finds both, and `git show main:docs/superpowers/plans/2026-12-10-review-18-ui-overview.md
      | grep -c '^## Ledger of rulings'` is 1, or the file was retired (`git log --diff-filter=D --oneline main --
      docs/superpowers/plans/2026-12-10-review-18-ui-overview.md`). Loose-ends: use the same ledger-or-retired check on
      `docs/superpowers/plans/2026-12-12-ui-loose-ends.md`, plus its code marker: `git grep -n 'HOOK_EXCEPTIONS\|enum SettingChange'
      crates/jetty-ui/src crates/jetty-config/src` prints nothing (its Tasks 4 and 5 delete both). If either
      plan has not landed, tell the owner and stop.
- [ ] Read both plans' ledgers. List every name below that they renamed, moved or deleted: `WindowSettings`,
      `settings_view`, `view_settings`, `ime::allowed` (the IME gate), `link_worker` and its `HOOK_EXCEPTIONS` entry,
      `test_events`, `layering`'s scans, `app/overview.rs`, `search.rs`, `WindowTarget`. Then list the Overview's own
      uses of "focus": `git grep -n 'focus' crates/jetty-ui/src/overview | grep -v '^\S*tests'`. Adjust the tasks
      below with a ruling for each item.
- [ ] Measure: `NONTEST` over `find crates/jetty-ui/src -name '*.rs' ! -name '*tests*' ! -path '*/tests/*'`. Record
      the table. Each file on #458's list that is now under ~400 drops out of its task, with a ruling. Each file past
      the line that #458 does not list, and that Task 14 does not take, goes on Task 15's issue list.
- [ ] #437 census. Callers of each helper:
      `for h in feed feed_after press_button press_with press_button_with release_with press_at release_at release_button move_to hover_with lose_release; do git grep -c "\.$h(" -- crates/jetty-ui/src ':!crates/jetty-ui/src/app/test_support.rs'; done`.
      At `e2722e68` the app's `feed` is called from `links_tests`, `paste_tests`, `pointer_tests` and `session_tests`.
      The 36 `.feed(` calls in `menus/mode/tests.rs` are `MenuNav`'s own `feed`, not the app's. The pointer steps that
      run outside a frame: `git grep -n '\.pointer(' crates/jetty-ui/src`. At `e2722e68` there are three: `app/view.rs`
      (the frame's own), and `feed_after` and `hover_with` in `app/test_support.rs`. The guard:
      `git grep -n 'take_interrupt' crates/jetty-ui/src`.
- [ ] Re-locate #457's names: `git grep -n 'struct ImeUi\|enum ImeStep\|fn allowed\|fn cursor_rect\|struct FocusReport\|enum LinkStatus\|enum BannerAction\|fn banner\|struct TokenWait\|struct WindowLife\|struct WindowSettings\|struct FocusState\|struct ScratchUi' crates/jetty-ui/src`;
      `ls crates/jetty-ui/src/app/*_view.rs crates/jetty-ui/src/app/view_settings.rs crates/jetty-ui/src/app/menu_mode.rs crates/jetty-ui/src/app/commands.rs`.
- [ ] Record the scans' hard-coded paths: `grep -n '"app\|join("app\|src/app' crates/jetty-ui/src/layering.rs`.

## Task 1: Pointer tests through the frame entry

- **Issue:** #437.
- **Files:** Modify `crates/jetty-ui/src/app/test_support.rs`, `app/pointer_tests.rs`, `app/links_tests.rs`,
  `app/session_tests.rs`, `app/paste_tests.rs`, `app/notice.rs` (its tests), and any other caller Task 0 found.
- **Requirement:** No test runs `ClientApp::pointer` outside `ClientApp::frame`. `feed` and `feed_after` are gone.
  The named helpers keep their names and signatures, and each one runs one frame:
  `press_at(pos)`, `release_at(pos)`, `move_to(pos)`, `press_button(pos, button)`, `press_with(pos, mods)`,
  `press_button_with(pos, button, mods)`, `release_with(pos, button, mods)`, `release_button(pos, button)`, and
  `hover_with(time, pos, mods) -> egui::CursorIcon` (the icon is read from the frame's `FullOutput`). A direct
  `feed(events)` becomes `frame(FrameIn::new(events))`, `feed_after(dt, events)` becomes
  `frame(FrameIn::new(events).after(dt))`, and `feed(Vec::new())` becomes `frame(FrameIn::idle())`. `lose_release`
  stays an egui-only pass (decisions table).
- **Allowed test-body changes, and only these:** a position is read after a frame has laid the window out (`settle()`
  or a frame, then `pane_rects`, `panel_rect`, `AREA`-relative constants re-derived); a `settle()` before an exact
  `take_sent()` assertion, to drop what the frame sends by itself (focus reports, pane sizes, pace); a positive
  assertion added under Review Focus 1. An expectation that has to change is a ledger line. It means the frame behaves
  differently from `feed`: pin today's frame behaviour, and open an issue if it is a bug.
- **Interfaces:** Consumes `FrameIn::{new, idle, after, at, screen, focused}` and `ClientApp::{frame, frame_then,
  settle}` (`app/test_support.rs`). Produces: no new helper. Task 2 relies on `git grep -n '\.pointer('
  crates/jetty-ui/src` printing only `app/view.rs`.
- **Tests:** no new test. Every existing caller of the helpers (Task 0's census) passes through the frame entry, with
  the `jetty-ui` test count unchanged; the Review Focus 1 assertions are added. The failing check: the
  `git grep -n '\.pointer('` above prints three lines before this task and one after.
- [ ] Replace the direct `feed`/`feed_after` calls, one test file at a time. After each file, run
      `cargo test -p jetty-ui <file's module>`, check the count matches before, and commit
      (`test(jetty-ui): <file> drives the pointer through the frame`, `Refs #437`).
- [ ] Re-point the named helpers, one helper at a time (`move_to` first: it has the most callers). Mixing frame-driven
      and `feed`-driven helpers in one test is sound while this is under way, because both advance egui's clock the
      same way. Fix each failure by its cause: a position from the old layout, an extra message from the frame, a
      widget taking the press, or timing. Record the census of causes in the ledger. Commit after each helper is green.
- [ ] For Review Focus 1, list the migrated tests whose assertions are all absences
      (`is_empty()`, `assert!(!…)`, `None`). Give each one a positive assertion that the input reached its target. If
      a test has no such assertion to make, record why in the ledger.
- [ ] Delete `feed`, `feed_after`, and `hover_with`'s own `pointer` call. Run `git grep -n '\.pointer('
      crates/jetty-ui/src`; expect one line, in `app/view.rs`. Run `cargo test -p jetty-ui` (record the count:
      unchanged from Task 0) and `scripts/check.sh`.
- [ ] Commit: `test(jetty-ui): pointer helpers run the window's frame; feed is gone` (`Refs #437`).

## Task 2: The `take_interrupt` guard in `handle_keys`

- **Issue:** #437 (its last sentence).
- **Files:** Modify `crates/jetty-ui/src/app/keys.rs`; tests in `app/ime_tests.rs` only if a case remains.
- **Requirement:** The guard exists for a `pointer` step run outside a frame. Task 1 removed the only one. Find out
  whether any frame can set the interrupt (`ImeUi::end`, called from `ime_event` on the key path and
  `ime_pointer_press` on the pointer path) and not reach `ime_output`, which takes it. Check every early return in
  `ui_frame`, `central`, `panes` and `pane_input` (`app/frame.rs`, `app/view.rs`), and `logic_frame` for a hidden
  window. If none can, delete the call and its comment. If one can, keep the call, rewrite the comment to name that
  path, and pin it with a test in `app/ime_tests.rs`. That test needs a preedit showing, the state that
  `a_click_in_another_pane_ends_the_composition` builds.
- **Tests:** `a_click_in_another_pane_ends_the_composition` (existing) pins "the interrupt goes out once, in the
  frame that asked". Only if a path remains: `an_interrupt_from_a_frame_without_ime_output_is_dropped_next_frame` in
  `app/ime_tests.rs` (state: that test's preedit; drive the path found; assert the next frame's
  `should_interrupt_composition` is false).
- [ ] Show that a test already pins "the interrupt goes out once, in the frame that asked": temporarily stop
      `ime_output` taking the interrupt and run `cargo test -p jetty-ui a_click_in_another_pane_ends_the_composition`;
      expect it to fail at "a frame later: dropped". Restore.
- [ ] Trace the paths above and record the answer in the ledger. Delete the guard, or rewrite its comment and add the
      pinning test (see it fail first, by deleting the guard).
- [ ] Run `cargo test -p jetty-ui` (count) and `scripts/check.sh`. Commit:
      `refactor(jetty-ui): handle_keys keeps no guard for a pointer step outside the frame` (`Fixes #437`).

## Task 3: The pure models leave `app/`

- **Issue:** #457 (first bullet).
- **Files:** Create `crates/jetty-ui/src/banner.rs`, `token_wait.rs`, `window_life.rs`. Modify `src/ime.rs` (gains
  `ImeUi`, `ImeStep`, `allowed`, `cursor_rect`), `src/focus_report.rs` (gains `FocusReport`, still under that name
  until Task 5), `lib.rs` (modules and docs), `app.rs` (modules and docs), `app/ime.rs`, `app/raise.rs`,
  `app/banner.rs`, `app/windows.rs` (imports). Delete `app/token_wait.rs` and `app/life.rs`.
- **Requirement:** Each type moves with its unit tests, which keep their names and assertions. The glue's
  `impl ClientApp` blocks stay where they are. `LinkStatus::of(&Link)` reads the app's private `Link`, so it becomes a
  function in the glue (`app/banner.rs`); the model's `LinkStatus` names no app type. Where the glue reads or writes
  `ImeUi`'s fields or calls its private `draw` (`self.ime.term`, `self.ime.draw(v)` in `ime_redraw`), that becomes
  an `ImeUi` method. It keeps today's order: the overlay of the terminal being left is removed before the new
  terminal is set. If the loose-ends plan reshaped `allowed` (the IME gate), it moves as that plan left it.
- **Interfaces:** Produces `crate::ime::{ImeUi, ImeStep, allowed, cursor_rect}`, `crate::focus_report::FocusReport`,
  `crate::banner::{LinkStatus, BannerAction, banner}`, `crate::token_wait::{TokenWait, TokenWaiter, Answer,
  TOKEN_WAIT, TOKEN_POLL}`, `crate::window_life::WindowLife`, all `pub(crate)`. Task 11 relies on `token_wait` and
  `focus_report` being in `src/`.
- **Tests:** no new test. The moved unit tests keep their names and assertions; `app/ime_tests.rs` runs unchanged and
  pins the overlay order (Review Focus 4); the test count is unchanged.
- [ ] Run `git grep -n 'struct ImeUi\|struct FocusReport\|enum BannerAction\|struct TokenWait\|struct WindowLife'
      crates/jetty-ui/src/app`; expect five hits (the check failing).
- [ ] Move one model per commit. After each, run `cargo test -p jetty-ui` (count unchanged),
      `cargo test -p jetty-ui layering`, and the doc build. Commit: `refactor(jetty-ui): <Type> is a model in src/`
      (`Refs #457`).
- [ ] Run the grep again; expect nothing. List the `app/` files with no `impl ClientApp`:
      `for f in crates/jetty-ui/src/app/*.rs; do grep -q '^impl ClientApp\|^impl eframe::App' "$f" || echo "$f"; done | grep -v tests`.
      Each one left must draw with egui or run a worker (at `e2722e68`: the dialog views, `dialog_frame`,
      `galley_cache`, `link_worker`). Add one sentence to `lib.rs`'s "Models and glue" section: `app/` also holds the
      window's drawing helpers and its workers, and a type that needs neither egui nor `ClientApp` lives in `src/`.

## Task 4: Glue file names and `SettingsState`

- **Issue:** #457 (the `*_view` bullet, `app/menu_mode.rs`, the `WindowSettings` clash).
- **Files:** Rename under `crates/jetty-ui/src/app/`, using the mapping in the decisions table (with each test module
  and subfolder: `settings_view/` becomes `settings_dialog/`). `app/menu_mode.rs` becomes `app/menus.rs`, and its
  `window_facts*` functions move to `app/command.rs` (renamed from `app/commands.rs`). `src/window_settings.rs` and
  `src/window_settings/` become `src/settings_state.rs` and `src/settings_state/`, and the type becomes
  `SettingsState`. Modify `lib.rs`, `app.rs` (module lists and docs) and every importer.
- **Requirement:** Use `git mv`, so history follows. No item changes except `WindowSettings` to `SettingsState` and
  `window_settings` to `settings_state`. A doc sentence that names an old file follows it. Before renaming, check
  each target name is free: `ls crates/jetty-ui/src/app/{activity,consent,reopen,scrollbar,settings_dialog,menus,command}.rs`
  must print nothing. A clash is a ruling. Task 0's findings win where the loose-ends plan already renamed one of
  these. If `app/command.rs` ends up past ~400 lines with `window_facts*`, Task 10 cuts it.
- **Tests:** no new test; test count unchanged; the `layering` scans pass (the module-docs scan names the new files).
- [ ] Run `ls crates/jetty-ui/src/app/*_view.rs crates/jetty-ui/src/app/view_settings.rs crates/jetty-ui/src/app/menu_mode.rs`
      and `git grep -c 'struct WindowSettings' crates/jetty-ui/src`; expect hits (the check failing).
- [ ] Rename in two commits: the glue files (`refactor(jetty-ui): glue files take their model's name`), then
      `SettingsState` (`refactor(jetty-ui): WindowSettings becomes SettingsState`). Both `Refs #457`. Each runs
      `cargo test -p jetty-ui` (count unchanged), `layering`, the doc build, and `scripts/check.sh`.
- [ ] Run the two checks again; expect nothing. `git grep -n 'WindowSettings' crates/jetty-ui/src` must print nothing.

## Task 5: One word for each kind of focus

- **Issue:** #457 (the five meanings).
- **Files:** Modify `crates/jetty-ui/src/lib.rs` (a "# Focus" section with the five words from the decisions table),
  `src/focus_report.rs`, `src/scratch.rs`, `app.rs`, `app/scratch.rs`, `app/raise.rs`, `app/keys.rs`, `app/view.rs`,
  `app/frame.rs`, and their tests' calls.
- **Requirement:** These renames, to be re-located by Task 0's greps. Test function names keep their names.
  - The keyboard: `ScratchUi::focus` → `has_keyboard`; `scratch::scratch_focus_after` → `scratch_keyboard_after`;
    `key_target`'s `scratch_focus` parameter → `scratch_has_keyboard`; `click_focus` → `give_keyboard`;
    `scratch_has_keys` → `scratch_has_keyboard`; `scratch_keys_after_view` → `scratch_keyboard_after_view`;
    `drop_scratch_keys` → `drop_scratch_keyboard`; `update_pane_focus` → `mark_keyboard_pane`.
  - Window focus: `FocusReport` → `WindowFocusReport`; `RaiseUi::focus` → `window_focus`; `report_focus` →
    `report_window_focus`; `key_focus_lost` → `window_focus_lost`; `lose_key_focus` → `lose_window_focus`.
  - Focus report: `FocusState` → `ReportedFocus`; `ClientApp::focus` → `reported_focus`; `report_terminal_focus` →
    `send_focus_reports`. (`forget_reported_focus`, `focus_changes` and `remembered_focus` already say it.)
  - Widget focus: `terminal_focus_id` → `terminal_widget_id`; `hold_keyboard_focus` → `hold_widget_focus`. Calls to
    egui's own API (`request_focus`, `has_focus`) and parameters that pass it straight through (`focus_safe`) keep
    egui's word.
  - Focus, alone: `Mirror::focused`, `move_focus`, `focus(term)`, `FocusDir` and `WindowFacts::focused` stay.
  - The Overview's uses that Task 0 listed: apply the rule. Each rename inside `src/overview/` is a ledger line.
- **Tests:** no new test; test count unchanged. The checks are the grep below and the empty wire diff (Review Focus 5).
- [ ] Count the bare `focus` names outside the "focus, alone" meaning:
      `git grep -nwE 'focus|click_focus|report_focus|lose_key_focus|key_focus_lost|FocusState|FocusReport|terminal_focus_id|hold_keyboard_focus|update_pane_focus' crates/jetty-ui/src -- ':!*tests*' | grep -v 'ClientMsg::FocusReport'`.
      Record the count; it must be above zero before you start (the check failing).
- [ ] Rename. Write the "# Focus" section. Run the grep again: every hit left is the tab's focused terminal, or a
      call to egui's API. Read each and record that in the ledger. Run
      `git diff main...HEAD -- crates/jetty-protocol crates/jetty-config docs/user`; expect it to be empty.
- [ ] Run `cargo test -p jetty-ui` (count unchanged), the doc build, and `scripts/check.sh`. Commit:
      `refactor(jetty-ui): one word for each kind of focus` (`Fixes #457`).

## Tasks 6 to 14: the splits (#458)

**The rule each split follows.** Cut along a seam the file already has. A seam is a type with its methods, a group
of `impl ClientApp` methods that call one model, or a pure helper set. Glue goes under `app/` and named after its
model (Task 4's convention). A pure part goes to `src/` (Task 3's rule). Each resulting file is under about 400
`NONTEST` lines, or its module doc says why. No field gets a second writer file. A test module moves with the code it
tests; one that tests both halves stays and changes only its paths.

**Files and tests of each split:** the file the task names, the new files its cut creates, their parent's `//!`
module list, and the importers. No new test: the `jetty-ui` test count is unchanged, the `layering` scans pass, and the
failing check is `NONTEST` over ~400 before the cut.

**The steps each split runs:**
- [ ] Run `NONTEST` on the file; expect it to be over ~400 (the check failing). If Task 0 found it under the line,
      record that and skip the task.
- [ ] Read the file's outline as it is now. Pick the seams from the candidates the task lists, or better ones.
      Record the new files and their sizes in the ledger.
- [ ] Move. Run `cargo test -p jetty-ui` (count unchanged), `cargo test -p jetty-ui layering`, the doc build, and
      `NONTEST` on every file touched.
- [ ] Run `scripts/check.sh`; record counts. Commit: `refactor(jetty-ui): split <file> along <seam>` (`Refs #458`,
      `Fixes #458` on Task 14).

The candidates below are seams seen at `e2722e68`. Plan 18, the loose-ends plan and Tasks 3 to 5 will have moved
some of them.

### Task 6: `app.rs` and `app/session.rs`

- **Pair:** the link is declared in one (`enum Link`, `impl Link`) and connected in the other.
- **Candidates in `app.rs` (1229):** the public option types and functions (`WindowTarget` if plan 18 left it,
  `WindowLaunch`, `OpenWindow`, `EditorVars`, `Screenshot`, `AppOptions`, `first_launch`, `not_launched`,
  `native_options`, `AppError`) go to `app/options.rs`. `ClientApp::new` (about 190 lines) goes to `app/new.rs`; a
  struct literal is not an assignment to the ratchet. `Link` goes to `app/link.rs`. `Dialog`, `Confirmed` and
  `PasteFrom` go to the dialogs glue. `ProfileState`, `load_bindings` and `load_profile_bindings` go to
  `app/bindings.rs`. `ShotState` and `maybe_screenshot` go to `app/screenshot.rs`. **Stays:** the module docs and
  list, `ClientApp` (the ratchet reads it from `app.rs`), `impl eframe::App`, and the small link and send methods. If
  that is still past ~400, the module doc says why (decisions table).
- **Candidates in `app/session.rs` (585):** connecting and restarting (`poll_link`, `reconnect_launch`, `restart`,
  `restart_server`, `connected`, `request`, `spawn_connect`, `spawn_restart`, `failure_text`) join `Link` in
  `app/link.rs`. Pacing and tracing (`pace`, `frame_done`, `trace_frame_end`, `trace_drawn`) go to `app/pace.rs`.
  **Stays:** `reset` (`reset_names_no_component_field` reads it from `app/session.rs`), `drain`, `handle` and the
  message appliers.

### Task 7: `app/view.rs` (664)

- **Candidates:** the banner's drawing (`restart_server_dialog`, `BANNER_FILL`, `banner_panel`,
  `banner_button_style`, `ask_restart_server`) goes to `app/banner.rs`, the banner model's glue. The chrome (`chrome`,
  `sync_title`, `window_opacity`, `tab_panel`, `draw_tab_panel`) goes to `app/chrome.rs`. The panes (`central`,
  `panes`, `pane_input`, `prepare_and_paint`, `pane_overlays`, `apply_render_changes`, `fit_grid`,
  `layout_geometry`, `pane_widgets`, `update_selection_ranges`, the keyboard-pane marker, `draw_lines`, `lane_rect`,
  `pane_lane`) stay, or become `app/panes.rs`, the glue of `src/panes.rs`. If they become `app/panes.rs`, `app/view.rs`
  goes.
- **Keep:** `pane_input`'s order is pinned by `a_frame_runs_the_windows_order`; it moves as one function.

### Task 8: `input_router.rs` (523) and `app/pointer.rs` (483)

- **Pair:** the router's second half is pointer rules, which `app/pointer.rs` calls.
- **Candidates in `input_router.rs`:** the wheel (`LINES_PER_NOTCH`, `WheelAction`, `wheel_action`, `WheelAccum`) and
  the clicks (`MULTI_CLICK_SECS`, `ClickCounter`, `cell_at`, `press_kind`, `middle_paste_target`) go to the pointer
  model (`src/pointer.rs`, 318 lines at `e2722e68`, if it stays under ~400; otherwise a child module of it).
  `ResizeKey` and `resize_key` stay, or go to `app/modes.rs`'s model if one exists by then. `KeyRouter` stays.
- **Candidates in `app/pointer.rs`:** hit tests (`on_panes`, `top_pane`, `pane_at`, `inner_of`, `separator_at`,
  `cell`, `pos_of`) and mouse reporting to programs (`reporting`, `report`, `release_lost_presses`,
  `release_reported`, `report_wheel`, `button_number`, `REPORTED_BUTTONS`). The reporting half is the likelier cut.
  It writes the reported-press state, so check the ratchet.

### Task 9: `app/keys.rs` (501)

- **Candidates:** paste (`paste_text`, `request_paste`, `paste_to`, `paste_mode`, `paste_from`, `send_paste`) goes
  to the paste glue (next to Task 4's `app/paste_dialog.rs`; the executor names it under the rule). Shortcuts
  (`run_action`, `run_builtin`, `carry_out_shortcut`, `shortcut_outcome`, `builtin_outcome`, `enum Shortcut`) go to
  `app/shortcuts.rs`, the glue of `src/shortcuts.rs`. **Stays:** `handle_keys` and the routing around it, focus
  movement, tab cycling and scrolling.

### Task 10: `app/command.rs` (528, plus `window_facts*` from Task 4)

- **Candidates:** the close questions (`Ended`, `tabs_close_ends`, `pane_close_ends`, `scratch_if`, `SCRATCH_BUSY`,
  `BOTH_BUSY`, `close_question`) are pure, so they go to `src/command/` or a `src/close_question.rs`. Launch building
  (`enum Launch`, `profile_of`, `launch_of`) goes next to the profiles. Text requests (`copy`, `request_text`,
  `next_request_id`, `request_span`, `select_all`) go to `app/requests.rs`. **Stays:** `run`, the dispatcher.

### Task 11: `app/raise.rs` (535)

- **Candidates:** the pure decisions (`enum Summons`, `summons`, `enum RaisePlan`, `raise_plan`, `enum Bring`,
  `RevealWait` with its `TokenWaiter` impl) go to `src/raise.rs`. This is possible once Task 3 has put `token_wait`
  and `WindowFocusReport` in `src/`. **Stays:** `RaiseUi` (it holds the activator and the key tap) and the
  `impl ClientApp` block.

### Task 12: `select_mode.rs` (742)

- **A model:** it becomes `src/select_mode.rs` plus children.
- **Candidates:** the queued motions (`Motion`, `Move`, `MoveQueue`, `Flight`) go to `select_mode/queue.rs`. Row and
  word geometry (`along_row`, `motion`, `row_bounds`, `scroll_needed`, `step_off_spacer`, `word_at`, `joined`,
  `cell_at`, `index_of`, `word_right`, `word_left`, `is_word_cell`) goes to `select_mode/motion.rs`. **Stays:**
  `SelectMode`, `SelectView`, `SelectInput`, `SelectOutcome`, `start_pos`. Its inline tests stay with `SelectMode`
  and reach the children through paths.

### Task 13: `app/links.rs` (455)

- **Candidates:** the pill (`PILL_GAP`, `PillCache`, `pill_job`, `pill_place`, `hover_pill_text`,
  `draw_link_pill`) goes to `app/link_pill.rs`. If the loose-ends plan left `drain_link_worker` here, it goes next to
  `app/link_worker.rs`.

### Task 14: the Overview (`src/overview/`, `app/overview.rs`) and `search.rs`

- **Why here:** plan 18 owned these files while it ran. It landed in `260e250a`, and its review put them on #458
  (the issue's comment). `NONTEST` at `260e250a`: `overview/overlay.rs` 805, `overview/model.rs` 783,
  `overview/list_state.rs` 574, `search.rs` 511, `overview/preview_state.rs` 458, `app/overview.rs` 455,
  `overview/rows.rs` 453, `overview/actions.rs` 412. Task 0's measure wins: a later fix may have moved lines (#466
  moves `PasteFor` to `overview/paste_pin.rs`).
- **The rule here:** `src/overview/` is one model with its drawing, so its new files stay under it, and `mod.rs`'s
  `//!` list names each one (the module-docs scan reads `overview/`). The state types keep their fields private, as
  plan 18 left them. Read plan 18's "Ledger of rulings" first.
- **Candidates in `overview/overlay.rs`:** the plain types first (`Focus`, `ToolbarItem`, `SHOW_FILTERS`, `Effect`,
  `RowKey`; about 180 lines). `RowKey` and `key_of` go with the list (`list_state.rs` or a child of it), not with the
  overlay.
- **Candidates in `overview/model.rs`:** the row and option types (`StateFilter`, `GroupBy`, `ListOptions`, `Keep`,
  `STATUS_ORDER`, `Place`, `Row`, `Collapsed`) to their own file; the status grouping (`status_view`) and the
  workspace grouping (`workspace_view`, `workspace_rows`, `worktree_groups`, `worktree_key`, `spans_worktrees`,
  `repo_line`, `most_reported_branch`) to children. **Stays:** `rows`, `notices`, `matches`, `selectable`,
  `select_next`.
- **Candidates in `overview/list_state.rs`:** the click sequence (the press and its hold on the rows) and the list's
  metrics (heights and paging).
- **Candidates in `overview/preview_state.rs`:** `PreviewGrid` and `visible_rows`.
- **Candidates in `overview/rows.rs`:** the painting of one row (`RowPaint`, `Cut`, `paint_row`, `fold_triangle`)
  away from `rows` and `row_clicks`.
- **Candidates in `overview/actions.rs`:** the Quit and End Everything list's text (`quit_all_text`, `line`) away from
  `row_actions` and `outcome`.
- **Candidates in `app/overview.rs`:** drawing (`overview_layout`, `preview_fit`, `prepare_overview`, `draw_overview`,
  `remember_overview_layout`) and effects (`overview_effects`, `show_overview_dialog`), each away from opening,
  closing and routing.
- **Candidates in `search.rs`:** the match model (`SearchEdges`, `SearchStatus`) away from `SearchBar`. `SearchBar`'s
  own `impl` is about 300 lines, so the file may stay near the line: its reason then goes in its module doc.
- **Two tidy-ups from #458's comment, not moves.** Each is its own commit, changes no test body beyond paths and
  leaves the test count unchanged:
  - The search box's text and the list's query are kept equal by convention (`field_mut()`, then `sync_query()`).
    One `OverviewState` method edits the field and syncs the query, and every caller uses it.
  - The thin `pub(super)` setters (`set_focus`, `push_effect`, `close_menu`): each one's doc says what a caller may
    use it for, or a method named for that use replaces it.
- [ ] After this task, run `NONTEST` over every file on #458's list and in its comment (with their new names), and
      every file the splits created. Each must be under ~400, or carry its reason in its module doc. Record the table.

## Task 15: Close the plan

- [ ] `git tag backup/ui-structure-pass-pre-rebase HEAD`, then `git -c rerere.enabled=false rebase main`. List the
      files both sides changed (`git diff --name-only <old-base>..main -- crates/jetty-ui apps/client tests/e2e`) and
      re-read each one; another plan may have edited a file this plan moved. Rebuild. Run `scripts/check.sh` and record
      every count, the `jetty-ui` test count beside Task 0's, and the doc build's warning count.
- [ ] Run the "Done when" checks and record their output. #437: `git grep -n '\.pointer(' crates/jetty-ui/src` (one
      line) and `git grep -n 'fn feed\b\|fn feed_after' crates/jetty-ui/src/app` (nothing). #457: Task 3's and Task
      4's greps (nothing), and Task 5's grep with each hit read. #458: the `NONTEST` table from Task 14.
- [ ] File one issue for every `jetty-ui` file still past ~400 `NONTEST` lines that neither #458 nor Task 14 took
      (Out of scope),
      with its count and the seams you saw. File an issue for each bug a pinned test exposed.
- [ ] Write "## Ledger of rulings" into this file and commit it
      (`docs(plans): the ui structure pass's ledger of rulings`, `Refs #458`).
- [ ] Land: run `scripts/land.sh` from the worktree and record the `land: LANDED <sha> on main` line. Comment on
      #437, #457 and #458 with that sha (`gh issue comment <n> --body "Landed in <sha>."`). Confirm each issue closed
      (`gh issue view <n> --json state`), and close any that `Fixes` did not. Remove the worktree and the branch.

## Ledger of rulings

Executed 2026-12-12/13 (base main 4c83f43c; rebased onto main 6c456ea8 before landing). Each ruling: what, why, cost
if wrong. Follow-ups filed: #503 (a press right after a dialog closes), #504 (a load-sensitive script test), #505
(files past 400 lines that #458 did not list), #506 (the pointer step's menu-mode refusal). Gate at the start: scripts
210 passed, cargo 5116 passed, 0 failed; `jetty-ui` 1385 tests; 16 doc warnings (the `-D warnings` doc build fails at
baseline, so each task checked "no more than 16"). Gate before landing: scripts 210, cargo 5167 passed, 0 failed;
`jetty-ui` 1400 (main 1401, less Task 2's deleted test); 16 doc warnings (main's 16).

- Pre-flight: both predecessors had landed. `WindowTarget` was already `src/window_target.rs` (Task 6 drops it). The
  IME gate moved with the loose-ends signature (`target: Option<ImeTarget>`). The roadmap's Kickoff says a session does
  not land; the owner's prompt says land, and wins. Task 5's focus grep needs `--` before its path.
- R0-5 / T5-1: the Overview's own "focus" (which part takes keys) takes the keyboard word: `Focus`→`KeyboardAt`,
  `set_focus`→`move_keyboard` (`give_keyboard` is `ClientApp`'s), `focus_toolbar`→`keyboard_to_toolbar`,
  `list_focus`→`list_has_keyboard`, drawn `focused` flags→`has_keyboard`. Cost: renames back.
- Task 1 (census of failures: 54 positions from the old layout, the tab bar taking the top 77 points; 7 extra frame
  messages; 2 presses a widget or the frame took; 0 timing). Changed expectations, each pinned: L1 a frame that ends a
  separator drag sends both panes' sizes before `SetRatio`; L2 a press that moves the keyboard sends focus reports in
  the same frame; L3 a press leaves menu mode in the key pass, so the menu-mode-over-Overview test re-enters it once for
  its last part (T1-1; the pointer pass's own refusal is no longer reached by a frame: #506); L4 a press in the first
  frame after a dialog closes hits the dialog's stale layer: the test settles a frame, the bug is #503; L5
  `reconnected_while` lays its split out with a frame, not `settle`. Review Focus 1: eight positive assertions added;
  the reconnect thumb case had passed for the wrong reason (its press missed the thumb).
- T2-1: no frame sets the interrupt and misses `ime_output`, so the guard went, and with it
  `an_interrupt_that_no_frame_sent_does_not_outlive_the_next_frame`, which drove `ime_pointer_press` between frames and
  pinned only the guard. Count 1385→1384. `ime_output`'s comment carries the invariant. Cost: a future early return
  before `ime_output` goes uncaught.
- T3: `ImeTarget` and `target_of` moved with `ImeUi`; the glue's field accesses became `other_than`, `belong_to`,
  `clear_output_for`, `set_output_for`, `output_is_for` (the overlay order kept); `LinkStatus::of` became the glue's
  `link_status`; `held_dialog` stays in `app/` (it builds the app's `Dialog`). `src/ime.rs` reached 418 and Task 14 cut
  it (`ime/ui.rs`).
- T4: `menu_settings` serves `SettingsState` and the zoom and tab-bar menus; `command.rs` serves `Command` and
  `WindowFacts`. `a_context_menu_s_facts_aim_at_what_was_clicked` stays in `app/menus.rs`'s tests (its `two_tabs`
  helper). A dated spec that names `app/menu_mode.rs` stays as written.
- T5-2: UI copy and the egui id string `jetty-terminal-focus` are unchanged; `layering.rs`'s synthetic scan samples
  follow the identifiers they imitate.
- T6: `Link` and the connection half of `session.rs` moved together (`app/link.rs`); ratchet methods
  `wait_for_connection`, `take_end`, `forget_sent_hz`, `ShotState::pending`. `ProfileState`'s fields keep their
  `pub(super)` (same scope as in `app.rs`). `app.rs` (558) and `app/dialogs.rs` (445) say why in their module docs; a
  review noted `Dialog`'s types could take their own file (#505).
- T7: `app/view.rs` became `app/panes.rs`, `app/chrome.rs`, the banner's drawing in `app/banner.rs`, and
  `apply_render_changes` in `app/render_changes.rs`; `use crate::chrome` became `crate::chrome::` paths.
- T8–T11: `ResizeKey` stays in `input_router.rs` (no modes model); wheel and clicks are `src/pointer/` children; the
  reporting glue is `app/pointer/report.rs`; the paste glue is `app/paste_check.rs` (its model); close questions are
  `src/command/close.rs` and launch building joins `src/profiles.rs` (`app/profiles.rs` its glue); `next_request` keeps
  one writer in `app/requests.rs`; item-level `#[cfg(test)]` re-exports are allowed (as `OVERVIEW_KEYS` was);
  `src/raise.rs` takes the pure decisions; ten lines of trivial raise test fixtures are duplicated rather than widen a
  test module; `Bring::msg` is `pub(crate)` for a test helper.
- T12: `Flight` and `Move` fields are `pub(super)` (their old scope; `MoveQueue`, the type with an invariant, keeps
  private fields); `select_mode.rs` 451 says why (one state machine).
- T13: `drain_link_worker` stays in `app/links.rs`: the pill cut alone brought it under the line, and
  `app/link_worker.rs` (601) does not grow.
- T14: run in five reviewed parts. Children hold `impl` blocks so no field widens; methods used across the Overview are
  `pub(in crate::overview)`; plain-types files many siblings import are siblings (`overlay_types.rs`, `row_types.rs`);
  `PreviewGrid::grid_mut` is the one accessor added; `search.rs` lost its visible-matches half (`search/visible.rs`)
  after a review found its "would widen" reason false; one `edit_query` method edits the search box and syncs the
  list's query (the paste path's sync is now conditional, a no-op change: `set_query` ignores an equal query); the
  three setters' docs say what they are for. The four files past 400 that Task 14 found (`settings_dialog/draw.rs`,
  `settings_state.rs`, `app/activity.rs`, `app/settings_dialog.rs`) are Task 4 renames, not splits: #505.
- T15: rebased onto 6c456ea8 with 13 commits resolved by hand, each commit build-checked
  (`cargo check -p jetty-ui --all-targets`); main's preview input-method work, column follow, system fonts and the
  removal of `preview_hold` were carried into the moved files; main's new `focused` preview flag is `has_keyboard`
  (R15-1), its `set_focus` test helper `move_keyboard` (R15-2). A script test failed twice under load and passed alone:
  #504.
