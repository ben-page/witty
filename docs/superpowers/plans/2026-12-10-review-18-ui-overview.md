# UI Overview Restructuring Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The Overview's list, preview and row menu are separate types with private fields, and its drawing code
reads the state and returns what the pointer did instead of writing model fields. The preview is painted only from
a renderer prepared in the same frame (#318).

**Architecture:**
- **State, four types.** `OverviewState` (45 fields at `0d7ac49b`) becomes `ListState` (options, folds, the view,
  the rows, selection, the pin, the click hold, the list's last drawn metrics), `PreviewState` (the previewed
  terminal, the stream and its screen, the copied grid, dwell and seen, the key router, the paste pin), `RowMenu`
  (entries, highlight, anchor) and a thin `OverviewState` (the three, the keyboard focus, the effect queue, the
  dialog slot). Only `OverviewState` pushes an `Effect`. Every field is private.
- **The view returns feedback.** `frame::draw` takes `&OverviewState` and returns one `Copy` struct, `Feedback`.
  `OverviewState::apply` turns it into state changes and effects in today's draw order (backdrop, toolbar, rows,
  footer, row menu). The compiler then shows that drawing writes nothing. The shell sets the line mode before it.
- **One list.** `rows`, `texts` and `tops` become one `Vec<Entry>` of `{ row, text, top }` plus the list's height.
  `row_text::texts` is told the grouping the rows were built with; it stops inferring it from row order.
- **`list.rs` is cut by job:** `row_text.rs` (pure text and heights), `toolbar.rs`, `rows.rs`, `row_menu.rs` (all
  drawing). State: `overlay.rs`, `list_state.rs`, `preview_state.rs`, `menu_state.rs`. Plain data the view, the
  state and the shell exchange: `feedback.rs`.
- **One rule for the preview's source.** `PreviewState::source` is the only place that picks between the window's
  screen and the streamed one; prepare and paint both go through it. The stream's screen is stored with its
  terminal, so a screen of another terminal cannot be shown.
- **Dependencies point down.** `WindowTarget` moves to a module the Overview's model and the shell both import;
  `route_update` and `UpdateRoute` move to plan 17's `crate::mirror`; `overview/` imports nothing from `crate::app`.
- **One single-line field.** A pure `LineField` (text, a byte cap, chord-text suppression, one insert path for
  typed and pasted text) backs the scrollback search bar and the Overview's search box.
- **Not changed:** the pure model (`model.rs`, `actions.rs`) apart from two imports and the shared status set; the
  wire; `Mirror`'s shape (plan 17); `KeyMode` and `input_owner()` (plan 17) except as Task 15 says (menu mode ranks
  above the Overview, and records the surface it began over: #456, #452); the command table and Help's key rows
  (plan 16); the IME gate's truth table (ADR-0025) and the pointer's; what each key does, except the rows of the
  decisions table.

**Tech Stack:** Rust (edition 2024), egui, eframe and egui-wgpu at the versions `Cargo.lock` pins. No new dependency.

**Spec:** issues #217, #218 (the Overview bullets its hand-over comment leaves to plan 18), #318, #161 (the field
half), #184, #180, #122 (three bullets), #231 (one naming bullet, handed over by plan 17), #456 and #452 (handed
over by plan 17's ledger: ruling T7-e and the pinned list). Read each with
`gh issue view <n> --comments`; the issue wins where this plan is silent. Roadmap:
`docs/superpowers/plans/2026-12-09-review-00-roadmap.md`. **Binding:** `docs/engineering/standards.md` (§1.3 size,
§1.4 the hot path, §3 testing), ADR-0006 (vocabulary), ADR-0021 (the Overview), ADR-0025 (input methods).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Which screen the preview shows (#318) | Paint: the window's screen when the terminal is in this workspace and the window has one, else the streamed screen. Prepare: strictly by workspace membership. They differ for a terminal in the workspace with no window screen and a streamed one. | Paint's rule, for both. It shows the newest screen the window holds and never a stale window copy of a foreign terminal. | Strict membership for both: the preview is blank until the window's first update for that terminal. Same code size. |
| When a pointer action in the Overview takes effect | The toolbar changes focus and grouping in the middle of drawing; rows and the row menu at the end of their own pass. | All of a frame's feedback is applied after the draw. `apply` reports a change and the shell asks for a repaint, so it shows without further input. This is what makes "drawing writes nothing" checkable. | Keep mid-draw writes for the toolbar: its focus outline moves one frame sooner, and drawing keeps a `&mut` to the state. |
| #161 (the search bar drops input-method commits) | Input methods are off while the search bar or the Overview is open (the D11 gate), so nothing can be composed. | In: one `LineField` with one insert path, used by both boxes. Out, and #161 stays open: opening the gate while a field has the keyboard, sending the commit to the field, showing the preedit in it, and the caret rect for the platform. That half changes ADR-0025's gate and can only be checked by hand on a machine with an input method. | Take the gate in here: one more behaviour change in a restructuring plan, with no headless test. |
| The Overview's search box (#218, #122) | Takes typed text and Backspace. No paste. Alt+letter types the letter. No length cap. | It takes what the search bar takes: the configured Paste chord, no text after a chord, control characters dropped, the same cap (`MAX_SEARCH_PATTERN`, 4096 bytes). | Share the type but keep the old rules behind flags: two behaviours in one field, and #218's bullet stays open. |
| A row menu longer than the window (#218) | One flat "Move to …" entry per other workspace; entries past the window's edge cannot be reached. | The same flat list in a scroll area no taller than the window; the keyboard's highlight is scrolled into view. No new interaction. | A "Move to" submenu: a shorter menu, but a second menu level with its own keys and a design the owner has not seen. |
| The row menu opened from the keyboard while the selected row is scrolled out of view (#122) | It opens where the row was last drawn (a stale rect). | The list scrolls the row into view and the menu opens beside it, from this frame's rect. | Open at the window's centre: correct, but detached from its row. |
| Vocabulary (#218, ADR-0006) | Placeholder "Search sessions"; a terminal row's menu says "End", its confirmation "End it?" / "End"; a workspace header says `window 3` (a raw id shown nowhere else). | "Search terminals"; "Close Terminal", "Close it?" / "Close" (the menus' verb for one terminal; "End" stays for a workspace and for everything); `another window`. The user docs follow in the same commit. | Rename the menus' Close Pane and Close Tab to End instead: moves menu letters and the snapshot plan 16 pins. Keep `window N`: a number the user can match to nothing. |
| The overlay's box is a "panel" in code (#231) | `OverlayRects::panel` and about 40 comments and test names; ADR-0006 keeps "panel" for the activity panel. | It becomes the Overview's "sheet" in identifiers, comments and test names. Nothing on screen changes. | Leave it: two things share one word. For another word, edit this row before the plan runs. |
| #184 (the row menu keeps the window mode it had at opening) | The mode is copied into the overlay when it opens. | In. The overlay keeps no copy: each call that needs it gets `OverviewFacts` from the shell. | Leave it: cosmetic, but one more field with a second writer. |
| #180 (PageDown moves too far in Group by Workspace) | A page is the list height divided by one row height, counted in selectable rows. | In. A page key moves the selection by at most one list height, measured top to top from the entries' tops; at least one row. Lists of equal rows page as today. | Leave it: `page` stays a row count the view must report. |
| Who owns the keys while menu mode is on over the Overview (#456) | `input_owner()` says `Overview`; `overview_keys` gives menu mode the first look at each key anyway, outside `input_owner()` (documented there, pinned by `under_the_overview_menu_mode_takes_the_keys_first`). | `input_owner()` ranks menu mode above the Overview: a new `InputOwner::Menu(Over)` between `Dialog` and `Overview`, where `Over` says whether the Overview is under it. The Overview's key loop asks `input_owner()` for each key. The pointer covers the panes for `Dialog`, `Menu(Over::Overview)` and `Overview`; the IME gate is off for every `Menu`. Both truth tables and what each key does stay as today, pinned by tests. The order is then stated once, and "the Overview covers the panes" stays a fact about what is drawn. | Reorder alone (menu mode as `Mode` above `Overview`, ruling T7-e): the pointer reaches the panes under the Overview while menu mode is on, and the other modes' end-on-Overview check misses them in the frame the Overview opens. Leave it: #456 stays open and two places order the owners. |
| Menu mode when the Overview opens from outside the window (#452) | Menu mode stays on under the Overview opened by the tray's Open Overview or Close All… (both reach the window as `ServerMsg::OverviewRequest`); resize mode, the search bar and select mode end (#278). | Menu mode records the surface it began over (`KeyMode::Menu(MenuOn, Over)`); `end_stale_mode` ends it when that surface changes: the Overview opened under it, or closed under it. Menu mode entered inside the Overview (Alt tap, Alt+letter) stays, as today. One end-stale check covers every route without listing them, and a menu bar never stays over a surface it was not opened on. | End it in `open_overview`: one line and no stored surface, but a second place that ends a mode by a condition, which plan 17 removed. End it whenever the Overview is open: no stored surface, but menu mode no longer works over the Overview (Alt+letter would open a menu and the next frame close it). End it only on opening: a reconnect with menu mode over the Overview keeps menu mode (as T7-b does without one), at the cost of rewriting the stored surface on close. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh ui-overview`. Never commit on `main`. The executing session
  lands itself with `scripts/land.sh` after its closing task, then removes its worktree and branch.
- TDD: every new check is shown failing once before it is trusted. The gate is `scripts/check.sh`. Report counts
  ("Passed: N, Failed: 0"), never "tests pass".
- Conventional Commits scoped by crate (`refactor(jetty-ui): …`, `fix(jetty-ui): …`). Stage by path. `Fixes #<n>`
  only where a task says so; #218, #161, #122 and #231 are shared or partly done here: `Refs #<n>`.
- Keep a ledger of rulings (each deviation from this plan, the reason, the cost if wrong). Report it at the end.
- One cut per task. Every task leaves the whole suite green. No behaviour change except the decisions table's rows,
  each with its own failing test. Any other user-visible difference found is a ruling, not a silent fix.
- Tests drive behaviour: inputs in (a view, a key, a `Feedback`, a streamed update), effects and visible state out
  (accessors that say what the user sees). A test line that touched a field a task moves is rewritten in that task,
  never to a longer field path. A rewritten test keeps its name and what it asserts.
- Nothing blocks the render loop. No allocation is added on the Overview's paint path: `Feedback` is `Copy` with no
  heap, and `apply` allocates nothing when the pointer did nothing. A cost question is a line for plan 19, not a
  bench here: this plan runs `scripts/check.sh` only.
- Standards: dependencies point inward (`overview/` never imports `crate::app`); no `unwrap`/`expect` outside
  tests; domain vocabulary; a file over about 400 lines or a function over about 60 is reviewed for a split.
- No wire change; `PROTO_VERSION` is not touched. `jetty_ui::WindowTarget` and what `lib.rs` exports of `overview`
  at Task 0 keep their names; `tests/e2e` and `apps/client` keep compiling (the gate builds both).
- This plan lists no keys. Help's rows for the Overview come from plan 16's command table. A task that changes what
  a key does edits that row and keeps plan 16's `every_listed_overview_key_does_something` passing.
- Paths written `overview/…` and `app/…` are under `crates/jetty-ui/src/`. Commands use
  `O=crates/jetty-ui/src/overview` and `A=crates/jetty-ui/src/app`; set both before pasting one.

## Review Focus

1. **A click's effect shows without further input.** Feedback is applied after the draw. Expected: a click on the
   search box, on Group by or on a fold asks for a repaint. *Pinned in Task 4.*
2. **The click hold and the pin survive the `ListState` cut.** The rows are not rebuilt between the presses of a
   double click, and a selected row keeps its place across rebuilds. *Pinned in Task 6 by the tests named there.*
3. **A status-view row before any heading.** `texts` no longer infers the grouping from row order. Expected: the
   text of every row of every existing fixture is unchanged. *Pinned in Task 6.*
4. **Stream bookkeeping across the `PreviewState` cut.** Two selection moves in one frame stop each stream once and
   send the last preview; a key release owed to the old preview never reaches the new one. *Pinned in Task 7.*
5. **A remembered search.** An Overview reopened with a query shows it in the box, Backspace edits it, and typing
   with the row menu open types nothing. *Pinned in Task 13.*

## Out of scope

- **#161's other half** (the IME gate, routing a commit to the field, the preedit in the field): stays open on #161.
- **#181** (two clones with one name read as one repo): stays open. It is in `model::repo_line`, which this plan
  does not restructure, and it needs a display decision. **#182** (the Show menu is cut off at narrow widths): stays
  open. It needs a layout decision and a visual check; `toolbar.rs` (Task 5) is where it lands.
- **#122, the rest:** the untested model paths, notices under a filter, `here` computed twice, row actions in
  window-modal dialogs, `raise.rs`'s size, `--overview --cwd-from`, the Reveal race, the drawing edge cases, the
  model tidy-ups. Done here: the search box (Task 13), the stale `selected_rect` (Task 11), the key edges (Task 8).
- **#218, the rest:** the menu bullets and the title cut (plan 16), the shared headless-frame harness (plan 17),
  the per-frame leftovers (plan 19). This plan moves the per-row string copies and does not remove them.
- **Plan 16 (`ui-commands`):** the command table and Help's rows. **Plan 17 (`ui-app-split`):** `Mirror` and the
  frame harness: consumed, not changed. `KeyMode` and `input_owner()`: changed only as Task 15 says (#456, #452);
  the other modes, the dialog's rank and `InputOwner`'s other variants stay. **Plan 19 (`perf-review`):** the preview's
  per-push cost; whether a preview may resize the real terminal. **Plan 12 (`review-docs`):** the standards text.
- A caret that moves, a selection or word delete in `LineField`: neither box has them today.

---

### Task 0: Pre-flight
- [ ] **Predecessors landed.** Each command must print a line; if one prints nothing, stop and tell the owner.
  Plan 13: `git grep -n 'pub mod convert' -- crates/jetty-protocol/src`. Plan 15: `git grep -n 'jetty-e2e' --
  Cargo.toml`. Plan 16: `git grep -n 'struct WindowFacts' -- crates/jetty-ui/src/command.rs`. Plan 17:
  `git grep -n 'enum KeyMode\|fn input_owner\|struct Mirror\b' -- crates/jetty-ui/src` (three hits).
- [ ] **Read** `docs/superpowers/plans/2026-12-10-review-1[3567]-*.md` and each one's execution record or ledger
  (in the file or the landing commit: `git log --grep 'review-1[3567]' --format='%h %s' main`). Record which of
  Tasks 1 to 15 they did, changed or made unnecessary. Look for: plan 14 or 17 moving `WindowTarget` (Task 2);
  plan 17's `Mirror` interface (`in_workspace`, `stopped_previews`, `stop_preview`, `term`: Tasks 1 and 3), its
  cut of `panes()` into input, prepare and paint (Task 1), `SearchBar`'s fields (Task 12), the one frame helper
  that replaces `overview_frame` and `window_frame`; plan 16's `WindowFacts` and its Overview row (Tasks 9, 10, 13).
- [ ] **Re-locate what the tasks name.** Record each answer. Where a name is gone, find it by its role.

| Role | Command |
|---|---|
| The overlay's state type and its field count (45) | `git grep -n 'struct OverviewState' -- crates/jetty-ui/src`, then `awk '/struct OverviewState \{/{f=1;next} f&&/^\}/{exit} f' <file> \| grep -cE '^\s+(pub(\([a-z]+\))? )?[a-z_]+: '` |
| Drawing code that takes the state mutably (`list.rs`, `frame.rs`) | `git grep -n '&mut OverviewState' -- $O` |
| Shell code that reads or writes a state field | `git grep -nE '\bov\.(preview_view\|dialog\|shown\|preview\|selected)\b' -- $A` |
| The shell's prepare and paint of the preview | `git grep -n 'fn prepare_overview\|fn draw_overview\|fn own_screen\|preview_key()' -- crates/jetty-ui/src` |
| The renderer key plan 10 named (`jetty_render::ViewKey::OverviewPreview`) | `git grep -n 'OverviewPreview' -- crates` |
| The update router, and where a screen update is routed | `git grep -n 'route_update\|UpdateRoute\|stopped_previews' -- crates/jetty-ui/src` |
| `Mirror`'s module and the methods plan 17 promised | `git grep -n 'struct Mirror\b\|fn in_workspace\|fn stopped_previews\|fn stop_preview' -- crates/jetty-ui/src` |
| `WindowTarget`'s definition and users | `git grep -n 'enum WindowTarget' -- crates apps`; `git grep -l 'WindowTarget' -- crates apps tests` |
| Where the Overview's keys enter (the `KeyMode` or `InputOwner` arm) | `git grep -n 'overview_keys\|KeyMode::\|InputOwner::Overview' -- crates/jetty-ui/src` |
| Menu mode under the Overview (Task 15): the key loop (`app/overview.rs`), the owner order and the end-stale check (`app/modes.rs`), the pin test (`app/keys.rs`), the end-stale table test, and every reader of the owner | `git grep -n 'fn overview_keys\|fn input_owner\|fn end_stale_mode\|fn under_the_overview_menu_mode_takes_the_keys_first\|fn a_mode_ends_when_its_owner_goes\|fn the_higher_owner_wins' -- crates/jetty-ui/src`; `git grep -n 'input_owner()\|InputOwner::Mode\|KeyMode::Menu' -- crates/jetty-ui/src` |
| `WindowFacts`' fields for "has a workspace" and the window mode | `git grep -n 'struct WindowFacts' -A45 -- crates/jetty-ui/src/command.rs` |
| The Overview's row in the command table and its tests | `git grep -n -i 'overview' -- crates/jetty-ui/src/command.rs crates/jetty-ui/src/help.rs`; `git grep -n 'every_listed_overview_key' -- crates/jetty-ui/src` |
| The search bar's query, chord-text flag and append | `git grep -n 'suppress_text\|fn append\|query' -- crates/jetty-ui/src/search.rs` |
| The headless harness: the test app, the frame helper, the output's shapes, a settings reload, what was sent | `git grep -n 'fn for_test\|fn overview_frame\|fn window_frame\|fn frame_in\|fn shapes\|fn reload_file\|fn take_sent' -- crates/jetty-ui/src` |
| The Overview's fixtures (`with_overview`, `jetty_view`, `with_two_cards`, `with_a_pinned_row`, `watch_repaints`, `other_workspace`; `open`, `sample`, `by_workspace`, `previewing_3`, `update`) | `git grep -n '^\(pub(super) \)\?fn ' -- $A/overview_tests.rs $A/preview_hold_tests.rs $O/overlay_tests.rs` |
| The status sets, the labels, the word "panel" | `git grep -n 'StatusView::Done' -- crates/jetty-ui/src`; `git grep -n '"Search sessions"\|"window {}"\|RowAction::End =>' -- crates/jetty-ui/src`; `git grep -n -i -c 'panel' -- $O $A` |
| What `lib.rs` exports of the Overview, and who else uses it | `git grep -n 'overview\|WindowTarget' -- crates/jetty-ui/src/lib.rs`; `git grep -n -i 'overview' -- tests/e2e apps` |
| Core-to-wire conversions in the Overview (expected: none; any found uses `jetty_protocol::convert`) | `git grep -n 'jetty_core::' -- $O $A/overview.rs` |

- [ ] **Check each issue's claim.** If one no longer holds, record a ruling and drop the task or the step.
  - #217: the count and the first two greps. At `0d7ac49b`: 45 fields; drawing writes 11 of them (`focus`, `toolbar`,
    `effects`, `menu`, `page`, `scroll_to_selected`, `selected_rect`, `list_offset`, `row_press`, `row_presses`,
    `lines`); `overlay_tests.rs` touches fields 83 times. #318: it holds while the two functions choose the source
    with two expressions.
  - #218, #231: the labels grep and the "panel" count; `row_actions` adds one `MoveToWorkspace` per other workspace
    and the menu's drawing has no `ScrollArea`.
  - #161, #122: `git grep -n 'Event::Text\|Event::Paste' -- $O/keys.rs` shows a hand-written append and a dropped
    paste. #184: `git grep -n 'set_window_mode' -- crates/jetty-ui/src` shows one caller, at opening.
    #180: `git grep -n '\bpage\b' -- $O` shows the height divided by one row height.
  - #456: `git grep -n 'menu_mode_event' -- $A/overview.rs` shows the call before the overlay's `key`, and
    `input_owner` returns `Overview` before it looks at the mode. #452: in `a_mode_ends_when_its_owner_goes`, the row
    "the Overview" still says menu mode does not end.
- [ ] Run `scripts/check.sh`; record the counts. Record the counts of `cargo test -p jetty-ui overview` and
  `cargo test -p jetty-ui search` as the baseline for the pure moves.

### Task 1: The preview is prepared from the screen it paints
- **Issue:** #318.
- **Files:** Modify: the file holding `prepare_overview` and `draw_overview` (`app/overview.rs` at `0d7ac49b`),
  `overview/overlay.rs`. Test: `app/overview_tests.rs`, `app/test_support.rs`.
- **Requirement:** One private function picks the preview's screen (the decisions table's first row). What prepare
  copies and whether paint adds the preview's callback both come from it. The shell contains no second choice: the
  `match` on `(own, …, &ov.preview_view)` is gone.
- **Tests:** `a_painted_preview_was_prepared_from_the_same_screen`. State: the Overview's view lists terminal 9 in
  another workspace, so it is streamed (`other_workspace` in `app/preview_hold_tests.rs`); the window's workspace
  shows 9 in a pane (`split` in `app/test_support.rs`); the window holds no screen for 9; one streamed update was
  applied to the preview directly (`update` in `overview/overlay_tests.rs` builds one). The issue establishes no
  production path to this state, so the test builds it. Paint is observed in the frame's output: a paint callback
  inside the preview's grid rect (`shapes` flattens the output; add a helper beside it that lists the callbacks'
  rects). Prepare is observed through its GPU-free half. Adversarial: all eight combinations of (in the workspace,
  a window screen, a streamed screen); a stale window screen of a foreign terminal with no stream paints nothing;
  nothing previewed paints nothing; the prepare half called twice in one frame (`prepare_until_current`).
- **Interfaces:** `ClientApp::preview_grid(&mut self, grid: Rect) -> Option<&mut GridView>`, the GPU-free half of
  `prepare_overview` (`None`: nothing to prepare). `OverviewState::sync_shown(&mut self, own: Option<&TermView>,
  fit: (u16, u16)) -> Option<&mut GridView>` beside the existing `screen(own)`. Task 7 moves both to `PreviewState`.
- [ ] Seam, no behaviour change: lift `prepare_overview`'s choice and copy, as they are, into `preview_grid`. Run
  `cargo test -p jetty-ui overview`: Task 0's counts.
- [ ] Write the test. Run `cargo test -p jetty-ui a_painted_preview_was_prepared`. Expect it to fail on the row (in
  the workspace, no window screen, a streamed screen): painted, not prepared.
- [ ] Route both through the one function. Run the test, then `cargo test -p jetty-ui`. Commit:
  `fix(jetty-ui): the Overview prepares the screen its preview paints` with `Fixes #318`.

### Task 2: `WindowTarget` moves below the model and the shell
- **Issue:** #217 (the model imports a shell type).
- **Files:** Create: `crates/jetty-ui/src/window_target.rs`, unless Task 0 found the type already outside `app.rs`
  (then record it and fix only the imports). Modify: `app.rs`, `lib.rs`, `overview/actions.rs`,
  `overview/overlay.rs`, the shell files and tests that import it.
- **Requirement:** A pure move; `jetty_ui::WindowTarget` keeps its public path. `git grep -n 'crate::app' -- $O`
  prints nothing (four files at `0d7ac49b`).
- **Tests:** No new test. `cargo test -p jetty-ui overview` keeps its counts; `apps/client` compiles unchanged.
- [ ] Run the grep and see the hits. Move the type with its docs. Run the grep: nothing. Run `cargo test -p jetty-ui`.
  Commit: `refactor(jetty-ui): WindowTarget sits below the Overview's model and the shell` with `Refs #217`.

### Task 3: `route_update` moves to the session code
- **Issue:** #217.
- **Files:** Modify: `overview/overlay.rs`, `overview/overlay_tests.rs`, the module that defines `Mirror`
  (`crates/jetty-ui/src/mirror.rs` by plan 17) and its tests, the shell's `update_route`.
- **Requirement:** `UpdateRoute` and the routing rule, with its doc comment, are defined in `Mirror`'s module. Where
  `Mirror` answers `in_workspace`, `has_workspace` and `stopped_previews` itself, the rule becomes
  `Mirror::update_route(&self, term: TerminalId, streamed: Option<TerminalId>) -> UpdateRoute`; otherwise the free
  function keeps its signature. The overlay still reports a stopped stream as `Effect::StreamStopped`.
  `git grep -n 'route_update\|UpdateRoute' -- $O` prints nothing.
- **Tests:** `late_updates_of_a_stopped_preview_are_dropped_and_the_live_screen_wins` is split with every assertion
  kept: the routing table moves to the session module's tests as a table of ids and flags; what the overlay reports
  as streamed after each selection stays. The routing assertion inside
  `an_own_background_tab_preview_reads_the_window_copy_its_stream_feeds` moves the same way.
- [ ] Move the rule and the type; split the two tests. Run `cargo test -p jetty-ui`: the count rises only by the
  tests the split adds. Run the grep: nothing. Commit: `refactor(jetty-ui): the screen-update route lives with the
  session` with `Refs #217`.

### Task 4: The view returns its feedback
- **Issue:** #217 (drawing code writes model fields).
- **Files:** Create: `overview/feedback.rs`. Modify: `overview/frame.rs`, `overview/list.rs`, `overview/overlay.rs`,
  `overview/mod.rs`, `app/overview.rs`. Test: `overview/overlay_tests.rs`, `app/overview_tests.rs`.
- **Requirement:**
  - Every drawing function takes the state by shared reference. `frame::draw` returns `Feedback`: what the pointer
    did to the backdrop, the toolbar, the rows, the footer and the row menu, and the list's metrics this frame.
  - `OverviewState::apply` is its only consumer. It handles the parts in today's draw order, counts row presses
    (`ClickCounter`), starts and ends the click hold, and clears the scroll request and the row menu's first-frame
    flag once they were drawn. It returns whether anything changed; the shell then asks for a repaint.
  - The row menu is anchored at the selected row's rect from this frame's row pass, passed inside `frame::draw`.
    The shell sets the line mode before the draw.
  - `git grep -n '&mut OverviewState' -- $O/frame.rs $O/list.rs $O/preview.rs $O/card.rs` prints nothing.
- **Tests:** Unchanged and passing: every pointer test in `app/overview_tests.rs` (they run real frames), among them
  `a_click_outside_the_panel_closes_an_open_row_menu_first`, `a_click_outside_the_panel_closes_an_open_popup_first`,
  `the_gap_above_a_card_takes_no_pointer`, `a_click_on_a_heading_between_two_clicks_on_a_row_is_no_double_click`
  and the double-click tests. New, in `app/overview_tests.rs`: `a_click_in_the_toolbar_asks_for_a_repaint` (state:
  `with_overview`; `watch_repaints` records the requests; adversarial: a click on blank sheet space asks for none, a
  fold click asks for one). New, in `overlay_tests.rs`, with hand-built `Feedback` and no egui context (state:
  `open()`): `feedback_is_applied_in_draw_order` (a click outside the sheet with the row menu open closes only the
  menu; with a popup open it does nothing) and `an_empty_feedback_changes_nothing` (`apply` is false, no rebuild).
- **Interfaces:** `pub(crate) struct Feedback` (`Copy`, `Default`): `backdrop: Option<Backdrop>` (`Outside` or
  `Preview`), `popup_open: bool`, `toolbar: ToolbarFeedback`, `list: ListFeedback`, `clear_all: bool`, `menu:
  MenuFeedback`. `ListFeedback { viewport_height: f32, offset: f32, selected_rect: Option<Rect>, press:
  Option<(usize, f64)>, pressed_elsewhere: bool, clicked, select, fold: Option<usize>, menu_at: Option<Pos2> }`.
  `MenuFeedback { picked: Option<usize>, clicked_elsewhere: bool }`. `frame::draw(ctx: &egui::Context, s:
  &OverviewState, r: &OverlayRects, grid: Option<Rect>, look: &Look) -> Feedback`. `OverviewState::apply(&mut self,
  f: Feedback, has_workspace: bool) -> bool` (Task 9 replaces the `bool`).
- [ ] Write the three tests. Run `cargo test -p jetty-ui feedback_is_applied`. Expect a compile error (no `Feedback`).
- [ ] Add `feedback.rs` and `apply`; change the drawing functions to shared references. Run the three tests, then
  `cargo test -p jetty-ui`. Run the grep: nothing. Commit: `refactor(jetty-ui): the Overview's view returns its
  feedback` with `Refs #217`.

### Task 5: `list.rs` is cut into four files
- **Issue:** #217.
- **Files:** Delete: `overview/list.rs`. Create: `overview/row_text.rs`, `overview/toolbar.rs`, `overview/rows.rs`,
  `overview/row_menu.rs`. Modify: `overview/mod.rs`, `overview/frame.rs`, `overview/overlay.rs`, `overview/card.rs`.
- **Requirement:** A pure move. `row_text.rs`: `RowText`, `texts`, `short_folder`, `status_heading`, `Lines`,
  `lines`, `one_line`, the row heights and tops, `rows_in_view`, the Show labels, `action_label`. `toolbar.rs`: the
  toolbar, the search box, the Show menu, the footer. `rows.rs`: the row pass and row painting. `row_menu.rs`: the
  menu's drawing. `test ! -e $O/list.rs`; `git grep -nw 'Ui\|Painter' -- $O/row_text.rs` prints nothing; no new
  file is over about 450 lines (`wc -l`).
- **Tests:** `list.rs`'s six tests move with their code and pass unchanged: `one_line_breakpoint`,
  `short_folder_home_and_cut`, `texts_status_view_parts`, `workspace_header_texts`, `row_tops_follow_line_mode`,
  `rows_in_view_cover_the_viewport`.
- [ ] Move the code. Run `cargo test -p jetty-ui overview`: Task 4's counts. Run the three checks. Commit:
  `refactor(jetty-ui): overview/list.rs becomes row_text, toolbar, rows and row_menu` with `Refs #217`.

### Task 6: `ListState` and one list of entries
- **Issue:** #217.
- **Files:** Create: `overview/list_state.rs`, `overview/list_state_tests.rs`. Modify: `overview/overlay.rs`,
  `overview/keys.rs`, `overview/row_text.rs`, `overview/rows.rs`, `overview/toolbar.rs`, `overview/model.rs`
  (`select_next`'s parameter only), `overview/overlay_tests.rs`, `app/overview.rs`, `app/overview_tests.rs`.
- **Requirement:**
  - `ListState` owns the options, the folds, the view and what is derived from it (each terminal's status,
    `clearable`, the Show labels), the home folder, the line mode, the entries and their height, the selection and
    its key, the pin, the click hold and press count, the last drawn metrics, `refresh` and `select`. All private.
  - One `Vec<Entry>`; no parallel vector. `model::select_next` accepts the entries without copying rows (for example
    generic over `AsRef<Row>`); the model's own tests pass `&[Row]` unchanged. `row_text::texts` takes the grouping
    the rows were built with.
  - `OverviewState` reacts to what `refresh` and `select` report: it points the preview at the selection and drops a
    row menu whose row is no longer selected.
- **Tests:** Rewritten here: every line of `overlay_tests.rs` that reads or writes `list` or `selected` (22 at
  `0d7ac49b`) and the five `ov.selected` reads in `app/overview_tests.rs`. Tests that drive only the list move to
  `list_state_tests.rs`. Unchanged in what they assert: `selection_follows_its_row_when_the_view_changes`,
  `rows_are_rebuilt_only_when_their_inputs_change`, `a_filter_change_never_pins_the_selected_row`,
  `the_status_view_holds_a_selected_row_under_its_heading_across_rebuilds`,
  `status_view_holds_the_selected_row_until_the_selection_moves`, `a_changed_grouping_filter_or_query_drops_the_pin`,
  `a_pin_is_not_reused_after_the_selection_left_and_came_back`, `no_match_clears_selection_and_preview`,
  `list_options_survive_close_and_reopen`, and every `…below_a_pinned_row…` test of `app/overview_tests.rs` (five).
  New: `texts_follow_the_grouping_not_the_row_order` (state: the row builders of `texts_status_view_parts`;
  adversarial: a status-view terminal row with no heading before it, a pinned row, Quiet folded, Recently closed
  after the status rows, the workspace view's closed rows).
- **Interfaces:** `pub(super) struct Entry { pub(super) row: Row, pub(super) text: RowText, pub(super) top: f32 }`.
  `pub(crate) struct ListState`: `entries(&self) -> &[Entry]`, `height(&self) -> f32`, `selected(&self) ->
  Option<usize>`, `selected_row(&self) -> Option<&Row>`, `options(&self) -> &ListOptions`, `refresh(&mut self,
  closed: &[SessionView], mine: Option<WorkspaceId>) -> bool`, `select(&mut self, i: usize) -> bool`. `OverviewState`
  keeps the methods the shell calls today, forwarding to it, and gains `selected_row()`.
- [ ] Write `texts_follow_the_grouping_not_the_row_order`. Run it; expect a compile error (the new argument).
- [ ] Cut `ListState` out; rewrite the listed test lines. Run `cargo test -p jetty-ui`. Check:
  `git grep -nE '\b(s|ov)\.(list|selected)\b' -- $O/overlay_tests.rs $A` prints nothing. Commit:
  `refactor(jetty-ui): ListState owns the Overview's rows and selection` with `Refs #217`.

### Task 7: `PreviewState`
- **Issue:** #217; #318 (the rule's final home).
- **Files:** Create: `overview/preview_state.rs`, `overview/preview_state_tests.rs`. Modify: `overview/overlay.rs`,
  `overview/keys.rs`, `overview/preview.rs` (`PreviewGrid` and `visible_rows` move out; it keeps `preview_key` and
  the drawing), `overview/mod.rs`, `overview/overlay_tests.rs`, `app/overview.rs`, `app/preview_hold*.rs`.
- **Requirement:**
  - `PreviewState` owns the previewed terminal, the stream (its terminal and its screen in one field), the copied
    grid, the heading, the key router with its exempt chords, the paste pin, the typed mark, the dwell and what was
    sent as seen. Its fields are private.
  - `PreviewState::source` is Task 1's one function; `sync_shown` and the paint decision call it. The shell takes a
    joined stream's screen through a method, not a field.
  - `git grep -nE '\bov\.(preview|preview_view|shown)\b' -- $A` prints nothing.
- **Tests:** Rewritten here: the lines of `overlay_tests.rs` that touch `preview`, `preview_view` or `typed` (19 at
  `0d7ac49b`) and `ov.preview` in `app/preview_hold_tests.rs`. `visible_rows_keeps_the_cursor_row` and
  `preview_grid_copies_the_rows_that_fit` move to `preview_state_tests.rs`. Unchanged in what they assert:
  `preview_keys_go_to_the_terminal_except_overlay_chords`, `a_preview_key_goes_with_its_text_and_owes_its_release`,
  `selection_change_sends_preview_for_own_terminals_too`, `the_previewed_terminal_streams_into_the_preview_view`,
  `the_preview_is_marked_seen_after_a_focused_dwell`, `a_paste_goes_only_to_the_terminal_it_was_asked_for`,
  `overlay_never_sends_resize`, the 13 tests of `app/preview_hold_tests.rs` and Task 1's test. New:
  `two_selections_in_one_frame_stop_each_stream_once` (state: `open()`; select a foreign terminal, one of the
  window's own, then the foreign one again before the effects are taken; adversarial: an update for a terminal no
  longer streamed is not shown; a key held in the first preview is released to no terminal).
- **Interfaces:** `pub(crate) struct PreviewState`: `term(&self) -> Option<TerminalId>`, `streamed(&self) ->
  Option<TerminalId>`, `source<'a>(&'a self, own: Option<&'a TermView>) -> Option<&'a TermView>`, `sync_shown(&mut
  self, own: Option<&TermView>, fit: (u16, u16)) -> Option<&mut GridView>`, `apply_update(&mut self, u: &TermUpdate)`.
  `OverviewState::preview()` replaces the field; its other preview methods keep their signatures.
- [ ] Write the new test against methods. Run `cargo test -p jetty-ui two_selections_in_one_frame`. If it passes
  at once it pins today's behaviour: say so in the ledger and break the rule by hand once to see it fail.
- [ ] Cut `PreviewState` out; rewrite the listed lines. Run `cargo test -p jetty-ui`. Run the grep: nothing. Commit:
  `refactor(jetty-ui): PreviewState owns the Overview's preview and its one source rule` with `Refs #217`.

### Task 8: `RowMenu`, a thin `OverviewState`, and module docs that are true
- **Issue:** #217 (its last cut); #122 (the untested key edges).
- **Files:** Create: `overview/menu_state.rs`. Modify: `overview/overlay.rs`, `overview/keys.rs`,
  `overview/row_menu.rs`, `overview/mod.rs`, `overview/overlay_tests.rs`, `overview/tests.rs`, `app/overview.rs`, the
  test in `app/dialogs.rs` that sets `ov.dialog`.
- **Requirement:**
  - `RowMenu` owns its row, entries, labels, highlight, anchor and first-frame flag, its keys, and what a
    `MenuFeedback` does to it. It reports the chosen `RowAction`; `OverviewState` runs it.
  - `OverviewState` holds the list, the preview, the row menu, the focus and toolbar item, the effect queue, the
    dialog slot, the Quit All request and the window's workspace list, all private. The shell takes the dialog with a
    method. Record the field count (Task 0's awk): about ten.
  - The docs of `overview/mod.rs` and of each state file name the files as they now are. "Tested without a window"
    is true: with `S="$O/overlay.rs $O/list_state.rs $O/preview_state.rs $O/menu_state.rs"`,
    `git grep -nw 'Ui\|Painter\|Context' -- $S $O/keys.rs $O/feedback.rs $O/row_text.rs` prints nothing, and so
    does `git grep -nw 'Context' -- "$O/*tests.rs"`.
  - No state field is visible outside its file: `git grep -nE '^    pub(\((super|crate)\))? [a-z_]+:' -- $S` lists
    `Entry`'s three fields only.
- **Tests:** Rewritten here: every remaining field access in `overlay_tests.rs` (`focus` 23, `toolbar` 10, `dialog`
  9 at `0d7ac49b`). A test that set the focus by assignment sets it as a user does (Ctrl+Tab, Ctrl+F or a
  `Feedback`). `overlay_tests.rs` keeps the tests that need the whole overlay; shared fixtures (`open`, `sample`,
  `key`, `press`, `sent`) move beside `tab`, `term`, `view` and `ws` in `overview/tests.rs`. Unchanged in what they
  assert: `focus_cycles_list_toolbar_preview`, `escape_closes_only_from_list_or_toolbar`,
  `row_menu_opens_from_the_keyboard_and_runs_its_entry`, `filter_keys_change_the_filter`,
  `confirm_quit_all_request_opens_the_list_dialog`, `list_keys_open_end_and_rename`. New (#122's key edges; state:
  `open()` and `by_workspace()`): `escape_with_a_query_clears_it_from_group_by_and_from_show`,
  `the_keyboard_leaves_show_when_the_grouping_becomes_status`, `keys_on_an_empty_list_do_nothing` (after a search
  that matches nothing: the arrows, Enter, Delete, the Menu key).
- **Interfaces:** `pub(crate) struct RowMenu`: `actions(&self) -> &[RowAction]`, `labels(&self) -> &[String]`,
  `highlight(&self) -> usize`. `OverviewState::take_dialog(&mut self) -> Option<OverviewDialog>`, `focus(&self) ->
  Focus`, `menu(&self) -> Option<&RowMenu>`.
- [ ] Write the three new tests against methods. Run them; one that passes at once pins today's behaviour: say so
  in the ledger.
- [ ] Cut `RowMenu` out; make the last fields private; rewrite the listed lines; update the docs. Run the three
  greps of the requirement, then `cargo test -p jetty-ui`. Commit: `refactor(jetty-ui): RowMenu and a thin
  OverviewState with private fields` with `Fixes #217`.

### Task 9: The overlay keeps no copy of the window mode
- **Issue:** #184.
- **Files:** Modify: `overview/feedback.rs`, `overview/overlay.rs`, `overview/keys.rs`, `overview/menu_state.rs`,
  `app/overview.rs`, plan 16's test that feeds keys to the Overview. Test: `app/overview_tests.rs`.
- **Requirement:** `set_window_mode` and the stored mode are gone. `key`, `apply` and `choose` take `OverviewFacts`,
  which the shell builds from plan 16's `WindowFacts` at each call. A change of `[workspaces] window_mode` shows in
  the next row menu opened and in Shift+Enter, without reopening the Overview.
- **Tests:** `a_window_mode_change_reaches_an_open_overview` (state: `with_overview` over a view with two tabs, so
  Open in New Window is offered; the change arrives through `reload_file`; adversarial: both directions, a row menu
  open across the change still runs its entry, Shift+Enter right after the change). Unchanged in what they assert:
  `single_mode_offers_no_open_in_new_window`, `single_mode_opening_a_detached_workspace_shows_it_here_and_closes`.
- **Interfaces:** in `feedback.rs`: `#[derive(Clone, Copy)] pub(crate) struct OverviewFacts { pub(crate)
  has_workspace: bool, pub(crate) opens_windows: bool }`. `OverviewState::key(&mut self, ev: &Event, facts:
  OverviewFacts)`, `apply(&mut self, f: Feedback, facts: OverviewFacts) -> bool`, `choose(&mut self, action:
  RowAction, facts: OverviewFacts)`.
- [ ] Write the test. Run `cargo test -p jetty-ui a_window_mode_change`. Expect: after the change to single window
  mode the menu still lists Open in New Window.
- [ ] Pass the facts per call; delete the copy. Run the test, then `cargo test -p jetty-ui`. Commit:
  `fix(jetty-ui): the Overview reads the window mode at each use` with `Fixes #184`.

### Task 10: A page key moves one list height
- **Issue:** #180.
- **Files:** Modify: `overview/list_state.rs`, `overview/keys.rs`; the Overview's row in the command table only if it
  states a row count. Test: `overview/list_state_tests.rs`.
- **Requirement:** The decisions table's rule, computed from the entries' tops and the viewport height the view
  reported. No row count is stored. Before the list was drawn, a page is ten selectable rows, as today.
- **Tests:** `a_page_key_moves_at_most_one_list_height`. State: a workspace-grouped list of several cards (the
  builders `ws`, `tab` and `term` of `overview/tests.rs`; `by_workspace()`), the height given through a
  `ListFeedback`. Adversarial: two-line headers; a folded card; a viewport shorter than one row (moves one row); the
  last page stops at the last row; the status view with headings between the rows; PageUp from the first row; a list
  of equal rows moves exactly as many rows as before.
- [ ] Write the test. Run it. Expect the card case to fail: the selection's top moves more than the height.
- [ ] Implement. Run it, then `cargo test -p jetty-ui overview`. Commit: `fix(jetty-ui): a page key in the Overview
  moves one list height` with `Fixes #180`.

### Task 11: The row menu fits the window
- **Issue:** #218 (the row menu bullet); #122 (`selected_rect` can be stale).
- **Files:** Modify: `overview/row_menu.rs`, `overview/menu_state.rs`, `overview/overlay.rs`. Test:
  `app/overview_tests.rs`.
- **Requirement:** The menu is never taller than the window and stays inside it; its entries scroll, and the
  keyboard's highlight is always in view. Opening it from the keyboard first asks the list to scroll the selected row
  into view, so it opens beside the row. No entry is added, removed or reordered.
- **Tests:** `a_long_row_menu_stays_inside_the_window` (state: `with_overview` over a view with 40 workspaces, built
  as `with_two_cards` adds one; the menu opened with the Menu key; walk the highlight to the last entry and read the
  frame's shapes with `shapes`; adversarial: the menu opened by a right click near the window's bottom edge; Enter on
  the last entry runs it) and `the_row_menu_opens_beside_a_row_that_was_scrolled_away` (state: the same list, the
  wheel scrolled until the selected row is out of view, then the Menu key).
- [ ] Write both tests. Run them. Expect the last entries' rects outside the window, and the second menu at a rect
  where its row is not drawn.
- [ ] Implement. Run them, then `cargo test -p jetty-ui`. Commit:
  `fix(jetty-ui): the Overview's row menu scrolls and opens beside its row` with `Refs #218, #122`.

### Task 12: `LineField`, used by the scrollback search bar
- **Issue:** #218 (one shared single-line field); #161 (the field half).
- **Files:** Create: `crates/jetty-ui/src/line_field.rs`. Modify: `crates/jetty-ui/src/lib.rs`,
  `crates/jetty-ui/src/search.rs`, `app/search.rs` where it reads the query.
- **Requirement:** `LineField` is pure (no `Ui`). It holds the text, a cap in bytes, and whether the next `Text`
  belongs to a chord. Typed and pasted text enter through one insert path that drops control characters and stops
  before the first character that would not fit whole. Backspace removes one `char`, as both boxes do today.
  `SearchBar` keeps no query string or chord flag of its own. The search bar behaves exactly as before.
- **Tests:** Unchanged and passing: the 15 tests of `search.rs` (among them `search_bar_swallows_typing_and_paste`,
  `query_is_capped`, `alt_r_toggles_regex`, `find_chord_closes_the_bar_and_copy_chord_copies`) and the five of
  `app/search.rs`. New, in `line_field.rs`: `text_and_paste_enter_by_one_path`, `a_chord_types_nothing`,
  `the_cap_never_splits_a_character`. Adversarial: a paste with newlines and a NUL; a four-byte character at the
  cap's edge; the `Text` after Alt+letter, and the `Text` after that; Backspace on an empty field; a combining mark.
- **Interfaces:** `pub(crate) struct LineField`: `new(cap: usize) -> Self`, `with_text(cap: usize, text: &str) ->
  Self`, `text(&self) -> &str`, `event(&mut self, ev: &egui::Event) -> bool` (true when the text changed),
  `skip_next_text(&mut self)`, `clear(&mut self) -> bool`.
- [ ] Write the three tests. Run `cargo test -p jetty-ui line_field`. Expect a compile error.
- [ ] Add the type; make `SearchBar` use it. Run `cargo test -p jetty-ui search`: Task 0's counts plus three.
  Commit: `refactor(jetty-ui): one single-line field backs the search bar` with `Refs #218, #161`.

### Task 13: The Overview's search box is a `LineField`
- **Issue:** #218 (the search box bullet); #122 (Alt+letter types; a paste does not reach the box); #161 (field half).
- **Files:** Modify: `overview/overlay.rs`, `overview/keys.rs`, `overview/toolbar.rs`; the command table's row if it
  says the box takes no paste. Test: `overview/overlay_tests.rs`.
- **Requirement:** `OverviewState` holds the field and is the only writer of the list's query; the two are equal
  after every key. With the keyboard in the box: the configured Paste chord asks for the clipboard and the paste goes
  into the box; a chord types nothing; the cap is `MAX_SEARCH_PATTERN`. A paste asked for in the preview still goes
  only to its terminal. `git grep -n 'query.extend\|query.pop' -- $O` prints nothing.
- **Tests:** Unchanged in what they assert: `typing_in_search_edits_the_query_and_sends_nothing`,
  `escape_clears_the_query_then_closes`, `the_overview_chord_still_closes_from_search`,
  `a_paste_goes_only_to_the_terminal_it_was_asked_for`. New: `the_search_box_takes_a_paste_and_no_chord_text` (state:
  `open()`, the keyboard moved to the box by Ctrl+F; adversarial: Alt+letter; a paste with a newline; a paste that
  arrives after the keyboard moved to the list; a paste asked for in the box that arrives with the keyboard in the
  preview) and `a_reopened_overview_edits_its_remembered_query` (state: `list_options_survive_close_and_reopen`
  builds it; adversarial: Backspace first, typing with the row menu open, Escape twice).
- [ ] Write both tests. Run them. Expect: Alt+letter types the letter, and the paste is dropped.
- [ ] Implement. Run them, then `cargo test -p jetty-ui`. Run the grep: nothing. Commit:
  `fix(jetty-ui): the Overview's search box takes a paste and no chord text` with `Refs #218, #122, #161`.

### Task 14: One status set, one set of labels, the vocabulary
- **Issue:** #218 (the status sets bullet under Shared; the vocabulary bullet); #231 (the Overview's "panel").
- **Files:** Modify: `crates/jetty-ui/src/status.rs`, `crates/jetty-ui/src/end_workspace.rs`, `overview/actions.rs`,
  `overview/list_state.rs`, `overview/row_text.rs`, `overview/toolbar.rs`, `overview/frame.rs`, the shell's Overview
  file, `docs/user/notifications-and-tray.md`. Test: the tests beside each.
- **Requirement:**
  - "Done, Failed or New output" is decided by one function in `status.rs`; Mark Seen's offer and `clearable` call
    it. `git grep -n 'StatusView::Done *|' -- crates/jetty-ui/src` lists that one site (three at `0d7ac49b`).
  - A status heading is its marker's label; only "Quiet" is written in `row_text.rs`. Nothing on screen changes.
  - The three texts of the vocabulary row. First confirm that the Overview's End and the menus' Close Pane send the
    same message for one terminal; if they do not, keep "End" and record a ruling.
  - The overlay's box is the "sheet": `git grep -n -i 'panel' -- $O` lists only lines about the activity panel.
    Tests named for the panel are renamed in that commit, with nothing else in them changed.
- **Tests:** For the set and the headings, unchanged and passing: `marker_table_matches_spec_order`,
  `texts_status_view_parts`, `clear_all_sends_mark_all_seen_only_when_clearable`, `needs_you_is_never_auto_seen`. For
  the texts, edit the expectation first and see it fail: `workspace_header_texts` (`another window`, on the header
  line and on the two-line header's second line), the test in `overview/tests.rs` that reads the confirmation's text,
  and a new `the_row_menu_names_the_terminal_it_closes` (state: `open()`; the labels through `RowMenu::labels`;
  adversarial: a workspace row still says "End Workspace"; a busy terminal's question and its button).
- [ ] Set and headings: change, run `cargo test -p jetty-ui`, run the grep. Commit:
  `refactor(jetty-ui): one clears-on-sight set and one set of status labels` with `Refs #218`.
- [ ] Texts: edit the expectations, run `cargo test -p jetty-ui overview`, see three failures, change the strings
  and the user docs, run again. Commit: `fix(jetty-ui): the Overview says terminals, Close Terminal and another
  window` with `Refs #218`.
- [ ] Sheet: rename, run `cargo test -p jetty-ui` (same counts), run the grep. Commit:
  `refactor(jetty-ui): the Overview's box is its sheet, not a panel` with `Refs #231`.

### Task 15: Menu mode over the Overview: one input order, and the Overview's opening ends it
- **Issue:** #456 (`input_owner()` states the order the keys follow); #452 (menu mode ends when the Overview opens
  by any route).
- **Files:** Modify: `crates/jetty-ui/src/key_mode.rs`, `app/modes.rs`, `app/overview.rs` (`overview_keys`),
  `app/keys.rs` (`handle_keys`), `app/pointer.rs`, `app/ime.rs`, `app/menu_mode.rs` (entering records the surface;
  the module doc's "it ends when…"). Test: `app/keys.rs`'s tests, `app/modes.rs`'s tests, `app/pointer_tests.rs`,
  `app/ime.rs`'s tests, `app/ime_tests.rs`.
- **Requirement:**
  - The decisions table's two last rows. `input_owner()` orders dialog, menu mode, the Overview, the other modes,
    the input method and the terminal; its doc and `InputOwner`'s lose the "within `overview_keys`" exception.
  - "Is the Overview open" is read for ordering in one place, `ClientApp::surface()`; `input_owner` and entering
    menu mode use it. With `A` set, `git grep -nE 'self\.overview\.is_(some|none)\(\)|self\.dialog\.is_open\(\)' --
    $A/keys.rs $A/pointer.rs $A/ime.rs $A/modes.rs $A/overview.rs` lists only `input_owner`'s dialog line,
    `surface()` and `toggle_overview`'s toggle (at `e2722e68` it also lists `overview_keys`' loop guard).
  - `handle_keys` sends the frame to `overview_keys` for `Overview` and `Menu(Over::Overview)`. `overview_keys`
    asks `input_owner()` before each key: `Menu(Over::Overview)` gives it to menu mode; `Overview` gives it to menu
    mode's entry chords only (an Alt tap, Alt+letter: what the window's own key pass watches for too), then to the
    overlay; anything else ends the loop. The popup's Escape check stays where it is.
  - The pointer's "covered" is one pure `covers_panes(owner)`; the IME gate (`ime::allowed`) is off for `Menu(_)`.
    Neither truth table changes.
  - `end_stale_mode`: menu mode ends when `input_owner()` is not `Menu` of the surface it began over (it also still
    ends on focus loss and a dialog). Its doc and menu mode's module doc say so.
- **Interfaces:** in `crate::key_mode`: `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) enum Over {
  Panes, Overview }` (what the window shows under the menu bar); `InputOwner::Menu(Over)` between `Dialog` and
  `Overview` (`Mode` is then every other mode); `KeyMode::Menu(MenuOn, Over)`, with `menu()` and `menu_mut()` keeping
  their signatures. `ClientApp::surface(&self) -> Over` in `app/modes.rs`. `fn covers_panes(owner: InputOwner) ->
  bool` in `app/pointer.rs`, beside `ime::allowed`.
- **Tests (#456):**
  - Changed in one assertion each, ledger lines: `under_the_overview_menu_mode_takes_the_keys_first` (the owner is
    `Menu(Over::Overview)`; every key assertion unchanged); `the_higher_owner_wins` (menu mode's row moves above the
    Overview's: `Menu(Over::Panes)` alone and over the lower owners, `Menu(Over::Overview)` over the Overview; "no
    workspace" says `Menu(Over::Panes)`). Any other `InputOwner::Mode` that Task 0 found for menu mode, the same way.
  - New: `the_panes_are_covered_by_a_dialog_or_the_overview` (pure, every `InputOwner` value: `Dialog`,
    `Menu(Over::Overview)` and `Overview` cover; `Menu(Over::Panes)`, `Mode`, `Ime`, `Terminal`, `Nobody` do not);
    `allowed`'s table in `app/ime.rs` gains `Menu(Over::Panes)` and `Menu(Over::Overview)` (both off).
  - New, in `app/pointer_tests.rs` beside `a_press_over_a_pane_reaches_no_terminal_while_the_overview_owns_input`
    and on its fixture (`stacked_with_panel`, `all_report`): `a_press_over_a_pane_reaches_no_terminal_under_menu_mode_over_the_overview`
    (menu mode entered after the Overview opened: no report, no focus change, no selection). Adversarial: motion
    alone over a pane, with every terminal reporting all motion, so menu mode stays on through the pointer pass: no
    report; the press, which also leaves menu mode (`menu_event`): the pointer pass after it still finds the panes
    covered.
  - `the_input_method_runs_only_when_a_terminal_owns_the_keys` gains the case "menu mode over the Overview" (IME
    off, a commit types nothing).
  - New: `menu_mode_over_the_overview_is_asked_per_key` (state: `keyboard_on_1()`, `open_overview`). One frame
    holding an Alt tap, Escape, Escape: menu mode is entered, left, then the overlay closes. Adversarial: Alt+E with
    menu mode off opens Edit and the overlay sees neither; a menu letter that opens a dialog mid-frame (Help ▸
    About): the frame's later keys reach neither the overlay nor menu mode; with an egui popup open, Escape is
    skipped as today.
- **Tests (#452):** in `a_mode_ends_when_its_owner_goes`, the row "the Overview" says menu mode ends, and its
  "pinned, not changed" comment goes. New, beside it: `opening_the_overview_by_any_route_ends_menu_mode`. State:
  `keyboard_on_1()` with `toggle_menu_mode`; then each route, then `frame(Vec::new())`; expected: `app.mode` is
  `Normal`, the Overview is open, and the owner is `Overview` (`Dialog` where the route raises a list). Routes and
  adversarial cases:
  - the tray's Open Overview: `deliver(ServerMsg::OverviewRequest(OverviewRequest::Show))`; then an Escape in the
    next frame closes the Overview (menu mode did not take it);
  - a server request for Close All…: `OverviewRequest::ConfirmQuitAll` the same way: menu mode is off and the list
    owns the keys (record whether today's "a dialog" row already ended it);
  - the Overview's command (`run(Command::OpenOverview)`, as the toolbar button and the palette run it);
  - the Overview's own chord pressed with menu mode on: today menu mode takes every key while on; whatever it does
    with the chord is kept and recorded, and if the Overview opens, menu mode is off after the frame;
  - menu mode entered inside the open Overview (an Alt tap) stays across two empty frames;
  - the Overview closed under menu mode that began over it (`forget_overview_on_reconnect`): menu mode ends at the
    next frame; a reconnect with no Overview still keeps menu mode (T7-b's test unchanged);
  - the pointer's covered-ness and the IME gate across each route: `covers_panes` and `ime::allowed` give what they
    gave before the route.
- [ ] #456: change the two assertions and write the new tests. Run `cargo test -p jetty-ui owner`; expect a compile
  error (no `InputOwner::Menu`). Add `Over`, `surface()`, the new order, `covers_panes` and the per-key loop. Then
  show the tests catching the naive reorder once: make `covers_panes` true for `Dialog` and `Overview` only (what
  reordering alone gives the pointer), run `cargo test -p jetty-ui covered` and `cargo test -p jetty-ui
  under_menu_mode_over_the_overview`, and see the table and the motion case fail; undo. Run
  `cargo test -p jetty-ui`, run the grep. Commit: `refactor(jetty-ui): input_owner ranks menu mode above the
  Overview` with `Fixes #456`.
- [ ] #452: edit the row and write `opening_the_overview_by_any_route_ends_menu_mode`. Run it; expect menu mode
  still on after the tray's request. Record the surface on entering and end on its change in `end_stale_mode`. Run
  it, then `cargo test -p jetty-ui`. Commit: `fix(jetty-ui): opening the Overview by any route ends menu mode` with
  `Fixes #452`.

### Task 16: Closing
- [ ] `git tag backup/ui-overview-pre-rebase`, then `git -c rerere.enabled=false rebase main`. Re-read every file
  both sides changed, above all the shell's Overview file, the session module, `search.rs` and
  `app/test_support.rs`. Rebuild. Run `scripts/check.sh` and record the counts.
- [ ] Run the roadmap's "Done when" checks and record their output:
  - No drawing code writes an `OverviewState` field: with
    `D="$O/frame.rs $O/toolbar.rs $O/rows.rs $O/row_menu.rs $O/preview.rs $O/card.rs"`,
    `git grep -nE '&mut (self|OverviewState|ListState|PreviewState|RowMenu)\b' -- $D` prints nothing.
  - "Tested without a window" is true: Task 8's three greps; `git grep -n 'crate::app' -- $O` prints nothing.
  - `OverviewState`'s field count (Task 0's awk) and `wc -l $O/*.rs`.
  - No allocation added on the paint path: read `git diff main... -- $D` for `clone()`, `to_owned()`, `format!`,
    `collect` and `Vec::new` that are not moved lines. Record the result, or a line for plan 19.
- [ ] This branch closes #217, #318, #184, #180, #456 and #452. Comment, without closing, on #218 (left: the per-frame
  leftovers, for plan 19, and whatever plans 16 and 17 recorded as open), #161 (left: the gate, the commit's route,
  the preedit and the caret rect; `LineField::event` is where a commit enters), #122 (the bullets done here; the
  rest open) and #231 (the Overview's "panel" is done).
- [ ] If `2026-12-12-ui-loose-ends.md` landed first, its module-docs scan (`the_module_docs_name_every_module` in
  `layering.rs`) skips `overview/` by a named constant while this plan runs: name every module under `overview/` in
  its parent's module doc, delete the skip, run the scan, and close the issue that plan filed for the skip, if any.
  If it has not landed, it removes the skip itself.
- [ ] File a follow-up issue for anything deferred during execution. Write the ledger into this file as
  "## Ledger of rulings" (as plan 17 did), commit it, and report it.
- [ ] Land: `scripts/land.sh` from the worktree; record the sha it prints (`land: LANDED <sha> on main`). Then
  `gh issue close <n> --comment "landed in <sha>"` for each closed issue, and remove the worktree and the branch.

## Ledger of rulings

Executed 2026-12-12 (base main 41187a11, which already held this plan's amended text; rebased onto main before
landing). Each ruling: what, why, cost if wrong. Follow-ups: #466 (filed), #458 (sizes and structure, commented),
#122, #161, #218 (comments). Gate at the start: 4989 passed, 0 failed.

- Pre-flight: every issue claim held; no task dropped. `OverviewState` had 45 fields. Plan 15's `jetty-e2e` grep
  prints nothing because the workspace lists `tests/e2e` by path; the crate exists.
- R0-1: Task 1's fixtures `update` (to `mirror::test_views`) and `other_workspace`, `select_term` widened for the test.
- R0-2: `window_target` and `line_field` are named in `lib.rs`'s `//!` (plan 17's module-docs scan).
- R0-3: `Mirror::update_route(&self, term, streamed)` calls a private pure route function that a table of ids and
  flags tests; one test drives the method from real `Mirror` state.
- R0-4 / Task 4: `ToolbarFeedback` carries the Close button; `page` stayed a row count until Task 10. A right-clicked
  row menu now first draws in the frame after the click (`apply` asks for the repaint, so it shows at once).
- R0-5: `row_text_tests.rs` beside `row_text.rs`, declared from `overview/mod.rs` (the scan does not follow
  `#[path]`); `rows.rs` at 451 lines accepted for a pure move.
- R0-6, R0-8: field writes outside the listed files were rewritten (`collapsed`, `focus`, the dialog in
  `app/dialogs/tests.rs`); a focus is set as a user sets it; the moved overlay `sample` is `overlay_sample`.
- R0-7: the exempt chords and the paste pin stay on `OverviewState` (the close chord is read in every focus; the
  search box needs its own pin): `enum PasteFor { Preview(TerminalId), Search }`, `Search` added in Task 13 — a
  deviation from "PreviewState owns the key router's exempt chords and the paste pin"; cost: a later move.
- R0-9: `OverviewFacts { has_workspace, window_mode }` with `opens_windows()` — a bool loses `mode != Window` and
  `switches()`; built from the same two sources as `WindowFacts`, once per frame.
- R0-10: `LineField::key(&KeyUnit)` and `insert(&str)`, no chord flag (plan 17 pairs a press with its text);
  `SearchBar::query()` replaces the public field. A commit from an input method would enter through `insert`.
- R0-11: the status-set grep covers `Done|Failed|NewOutput` (3 sites to 1); Help's "Delete ends the row's terminal"
  became "closes" with the vocabulary row; the sheet rename reached `app.rs`, `app/view.rs`, the Overview's shell and
  tests, and the user docs.
- R0-12: #122's Find-chord-focuses-the-box and the Close button / Quiet heading pointer tests stay open on #122.
- R0-14: `the_higher_owner_wins` takes menu mode over the Overview as its own case (and an allow for its length).
- T6: `select_next` takes `impl IntoIterator<Item = &Row>` (copies no rows; the model's tests compile unchanged).
- T7: `PreviewState::apply_update` drops an update for any terminal but the streamed one (the plan's "a screen of
  another terminal cannot be shown"); nothing visible changes because the window's route already filters.
- T8: `keys.rs` and `feedback.rs` reach the private fields through about 14 narrow `pub(super)` methods (sibling files,
  no `#[path]`); `OverviewState` ends at 12 fields, not about ten (R0-7's two fields and the search field);
  `RowMenu::actions` is test-only.
- T10: a zero list height pages one row, as before (an earlier draft kept the last height; ruled back).
- T11: an open row menu keeps its last drawn place while its row is scrolled away (as before), and a keyboard-opened
  menu whose row is not drawn opens at the window's centre (as before): a menu that takes keys is always drawn. Only
  the keyboard open waits for its row to be scrolled into view, per the decisions row.
- T15 observations: Close All… before its list arrived used to leave menu mode on (the dialog row ended it once the
  list was raised); Ctrl+Shift+O with menu mode on is taken by menu mode and the Overview stays shut — kept, pinned.
- Closing: the rebase's one conflict (`app/ime.rs`) keeps both sides: menu mode off (this plan) and nobody-owns-the-
  keys off (ui-loose-ends). The module-docs scan's `overview/` skip is deleted (#464).
- Left for the structure pass (#458): `overlay.rs` 805 lines (its plain types are the first cut), `list_state.rs` 574,
  `preview_state.rs` 458, `rows.rs` 453, `app/overview.rs` 455; `RowKey` belongs with the list; the query field and
  the list's copy are kept equal by convention (`field_mut` then `sync_query`).
- Done when: no drawing function takes state mutably; "tested without a window" holds (Task 8's greps); nothing under
  `overview/` imports `crate::app`; no allocation added on the paint path.
