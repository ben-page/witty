# Drag Select Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** one, measured and left as today. With an activity selection held, Ctrl+C copies it (egui's
`Event::Copy`) and also reaches the focused terminal as a key, which can interrupt a running agent. Changing what
Ctrl+C does is a behaviour the user sees, so this plan pins today's behaviour with a test and files an issue with a
recommendation (Task 6, closing task). Every other decision is the plan's, with its cost in the table.

**Goal:** A selection dragged past a terminal's top or bottom edge keeps scrolling while the pointer is held there,
faster the farther it is (#584). The activity output does the same through the same helper (#537). A click in a
dialog leaves an activity selection alone (#579). The Copy command copies an activity selection, a join between
chunks shows the selected newline, and the #537 test gaps are filled.

**Architecture:** All in `crates/jetty-ui`.
- A pure helper, `crate::pointer::edge_scroll`: from how far the pointer is past an edge, whether the view can
  scroll that way, and egui's clock, it returns the whole rows to scroll this frame and when to repaint next. Its
  state is a `Copy` struct with no allocation. It asks for a repaint only while a drag is past an edge and the view
  can scroll that way.
- Terminal: the selection drag carries an `EdgeScroll`. Each pointer pass ticks it from `interact_pos`, sends rows
  through the wheel's path (`ClientApp::scroll` → `ClientMsg::Scroll`) and re-extends the head from the clamped cell,
  so the head follows rows as the server's view arrives.
- Activity output: `OutputState` carries an `EdgeScroll`. The drag scrolls its `ScrollArea` by rows × row height,
  with no animation, in place of today's `scroll_to_rect`.
- The output's pointer, Escape and copy act only while nothing covers the panes (`covers_panes`, the panes' rule).

**Tech Stack:** Rust 1.100, edition 2024; egui/egui-winit 0.38 (`Cargo.lock`). No new dependency.

**Spec:** the issues, paraphrased:
- #584: the drag's motion (`app/pointer.rs` `moved`, the `selection_drag` branch, `:285-293`) maps the pointer
  through `cell` (`app/pointer/hit.rs:75-84`), which clamps to the grid, and nothing scrolls. Wanted: held past the
  top or bottom, the terminal keeps scrolling (up into history, down toward live) and the head moves with it. It
  keeps going while the pointer is still, faster with distance.
- #537, the items taken (robust and bounded):
  - drag auto-scroll that keeps going while the pointer is still (today `select`, `output/selection.rs:102-121`,
    moves one row per frame, and only while frames arrive);
  - the half-row newline mark at a join between chunks;
  - the test gaps: triple-click, Escape, a drag past the edge, multibyte text;
  - the copy shortcut: measure it, and make the Copy command (Ctrl+Shift+C) copy an activity selection.
- #537, left (named in the closing task): keyboard extension and Ctrl+A, accesskit selection ranges, a selection
  continuing into another label, and the three known limits (D16 accepts the limits and the label item).
- #579: a press in a dialog clears the output's selection. The clear at `output/selection.rs:98-101` reads any
  press (`any_pressed() && !resp.hovered()`), and the panels draw before the dialogs.

**Already done (close or trim at landing):** none. Each item was checked live at f40bc55b: there is no auto-scroll
tick, the press clear is ungated, `ClientApp::copy` (`app/requests.rs:14-19`) reads only the terminal selection, and
`output/tests.rs` has no triple-click, Escape or edge test (`grep -n 'Escape\|triple' …/output/tests.rs`).
The dialog's Escape and copy guard (2979f090) is already in, so #579 is about the pointer only.

**Binding:** `docs/engineering/standards.md` §1.3 (file size), §1.4 (no per-frame allocation), §2, §3 (time as an
argument; no sleeps); ADR-0006 (vocabulary).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| One helper for both | Terminal: none. Output: `scroll_to_rect`, one row per frame. | `pointer/edge_scroll.rs`, pure, in rows. Both callers need rows (the terminal's unit; the output's row height), and a pure helper with `now` passed in is testable without egui. | Two copies drift apart. Driving egui's own scroll animation can't reach the terminal, whose scroll belongs to the server. |
| Speed | — | `4 + 0.5 × points past` rows/s, capped at 60. The first row goes at once on entry, and one frame's time counts at most 0.1 s. Measured in points, so it holds at any font. 60 rows/s is a 24-row screen in 0.4 s, near what one server round trip a frame keeps up with. | Rows-based distance changes with font size. With no cap, a stalled frame jumps hundreds of rows. Waiting for the first row adds a 250 ms dead zone. |
| Repaints | None while still. | `request_repaint_after(time to the next row)` (at least 4 ms), only while past an edge **and** the view can scroll that way. None at the history's end, at the live screen, or on the alternate screen. | A per-frame repaint while dragging wakes the window at the display rate for nothing. |
| Terminal scroll path | Wheel: `ClientMsg::Scroll { delta }`. | The same message, one per frame that has rows due. Room comes from the mirror (`viewport_offset < history` up, `> 0` down). The head is re-extended every pass while past an edge, so it lands on the rows the server's view brings. | `ScrollTo` (absolute) needs a position the client doesn't have yet. Re-extending only on motion leaves the head behind while the pointer is still. |
| Pointer outside the window | — | Read `interact_pos` (egui keeps it through `PointerGone`, `input_state/mod.rs:1338-1342`), not `hover_pos`. | With `hover_pos` the scroll stops when the pointer leaves the window, which is the commonest way past the top. |
| #579 gate | `keys = !Dialog` gates Escape and copy only (`app/activity.rs:171-175`). | `input = !covers_panes(owner)` gates the press-clear, Escape, copy and a held drag. It is the panes' own rule (`hit.rs:22-31`), so a dialog, the Overview or menu mode over it owns the pointer. A drag that loses the input ends as its release would. | A layer test per press repeats `layer_at`'s #503 handling in the widget. |
| Copy command | Copies only the terminal selection. | If an output has a selection, `Command::Copy` copies its text (`ActivityPanel::output` + the byte range, through `str::get`). Otherwise it copies the terminal's, as today. `window_facts().has_selection` counts it. Entering select mode ends an activity selection, so the selection select mode made is the one copied. | Ctrl+Shift+C keeps ignoring a visible selection (triage: the most valuable #537 item). |
| Ctrl+C | Copies the activity selection and reaches the terminal (to confirm in Task 0). | Left; pinned by a test; issue filed recommending that the output copy only through the Copy binding. | Changing it is user-visible: owner's call. |
| Newline mark at a join | None. | When the selection covers the newline byte between chunk *i* and *i+1* (`chunks[i+1].bytes.start == chunks[i].bytes.end + 1`), paint a half-row-wide rect in `selection.bg_fill` after chunk *i*'s last row, as egui does inside a galley (`text_selection/visuals.rs:58-59`). A cut long line has no newline, so it gets no mark. | — |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh drag-select` (`~/Solutions/jetty-drag-select`, branch
  `plan/drag-select`). Then `cd` there or use absolute paths. Never use the EnterWorktree tool. Never commit on
  `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). The full
  gate takes up to an hour here. Between commits, `cargo test -p jetty-ui`, `cargo clippy -p jetty-ui --all-targets
  -- -D warnings`, `cargo fmt` and `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-ui --no-deps` are enough. The full
  gate runs at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped `jetty-ui` (and `docs` for user docs), staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleeps in tests: time is egui's clock, which `FrameIn::after`/`at` and
  `Out::frame` (0.1 s a frame) set. Nothing new allocates per frame. Nothing blocks the render loop.
- Shared files, edited additively: `app/command.rs` (one line in `window_facts`), `app/requests.rs` (`copy`),
  `app/select_mode.rs` (one call in `enter_select_mode`), `app/activity.rs` (the flag), `docs/user/keyboard.md`,
  `docs/user/agents.md`.
- **Untouched:** `git diff main...HEAD -- crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/settings_state
  crates/jetty-ui/src/settings_state.rs crates/jetty-ui/src/conn crates/jetty-ui/src/app/connection.rs
  crates/jetty-ui/src/app/link_worker crates/jetty-ui/src/app/link_worker.rs crates/jetty-ui/src/app/links.rs
  crates/jetty-ui/src/app/link_pill.rs crates/jetty-protocol crates/jetty-server crates/jetty-config` prints nothing
  at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file at the end, under
  "## Ledger of rulings".

## Review Focus

1. **The head lands on the right line after the server's answer.** Scrolls are in flight while the mirror still
   shows the old rows. The head must come from the view as it is in each pass, never from a predicted line. Task 3's
   head test emulates the answer between frames.
2. **No idle wakeups.** Once the pointer is back inside, released, lost, covered, or at the end the view can reach,
   `repaint_delay` is `Duration::MAX`. Tasks 3 and 4 assert it.
3. **The drag's own terminal scrolls**, not the pane under the pointer. Dragged out of terminal 1 over terminal 2,
   only terminal 1 gets `Scroll`. Task 3 pins it.
4. **Estimated chunk heights while auto-scrolling** (#537): the output scrolls into chunks not yet laid out, and
   `place`'s anchor shift runs in the same frames. Task 4 checks the copied text against the exact byte slice, so a
   jump would show.
5. **A real window** (NOT MEASURED here). Does X11 and Wayland motion keep arriving outside the window while a
   button is held? In a maximized window whose grid reaches the screen's bottom, the pointer cannot pass that edge.
   The closing task files both as an owner hand check.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts in the ledger.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-ui/src/pointer.rs crates/jetty-ui/src/pointer crates/jetty-ui/src/app/pointer.rs crates/jetty-ui/src/app/pointer crates/jetty-ui/src/app/activity crates/jetty-ui/src/app/activity.rs crates/jetty-ui/src/app/requests.rs`.
      Read each diff (links-window may touch `app/pointer.rs`'s link calls) and adjust the tasks, with a ruling.
- [ ] Re-locate each cite with `grep -n`: `fn moved`, `selection_drag()` in `app/pointer.rs`; `fn cell` in
      `hit.rs`; `fn scroll(` in `app/keys.rs`; `any_pressed` and `scroll_to_rect` in `output/selection.rs`;
      `let keys =` in `app/activity.rs`; `has_selection:` in `app/command.rs`; `fn copy` in `app/requests.rs`;
      `fn enter_select_mode`. Run `wc -l crates/jetty-ui/src/pointer.rs crates/jetty-ui/src/app/activity/output/tests.rs`.
- [ ] Confirm in the egui 0.38 registry source: `PointerState::interact_pos` ignores `PointerGone`;
      `Ui::scroll_with_delta_animation` exists, and a positive `y` moves content down (shows earlier text);
      `ScrollAnimation::none()` exists. Also confirm egui-winit's `is_copy_command` is `command_only() && C`, so
      Ctrl+Shift+C makes no `Event::Copy`.
- [ ] Measure the copy shortcut. Write a throwaway test from a copy of `selected_activity_output`
      (`settings_dialog/tests/shortcuts.rs:850`; Task 5 copies it into `activity_tests`), with a
      Ctrl+C frame (press with `Modifiers::CTRL`, `Event::Copy`, release). Record whether `CopyText` appears and
      whether a `ClientMsg::Key` press with key C reaches the focused terminal. Then do the same with Ctrl+Shift+C.
      Delete the test and record the answers; Task 6 pins them.

## Task 1: Test files split before they grow (pure moves)

- **Files:**
  - `crates/jetty-ui/src/pointer.rs` (408 lines): its `mod tests` → `pointer/tests.rs` (`#[cfg(test)] mod tests;`).
  - `crates/jetty-ui/src/app/activity/output/tests.rs` (795 lines): the harness (`Out`, `styled`, `input`,
    `drawn_chunks`, `copied`, `words`, `lines`, `area`, …, up to the first `#[test]`) stays, `pub(super)`.
    - The layout tests (`chunks_are_…` through `the_content_height_…`, plus `loading_no_output_…`) →
      `output/tests/layout.rs`.
    - The selection tests (`a_press_beside_…`, `a_selection_across_two_chunks_…`, `a_selection_whose_middle_…`,
      `a_double_click_…`) → `output/tests/selection.rs`.
- **Requirement:** names and bodies unchanged; only `mod`/`use` lines change. `cargo test -p jetty-ui --lib
  pointer::` and `cargo test -p jetty-ui --lib activity::output` give the same counts before and after.
- [ ] Move, count, run the untouched check and `scripts/check.sh`. Commit
      `refactor(jetty-ui): the pointer and activity output tests load from their own files` (`Refs #584 #537`).

## Task 2: The edge auto-scroll helper (#584, #537)

- **Files:** create `crates/jetty-ui/src/pointer/edge_scroll.rs` (with in-file tests). In `pointer.rs`, add
  `mod edge_scroll;`, `pub(crate) use edge_scroll::{EdgeScroll, EdgeStep, Room, past_edge};`, and one module-doc line.
- **Interfaces (produced):**
  - `pub(crate) const EDGE_MIN_RATE: f32 = 4.0; EDGE_RATE_PER_POINT: f32 = 0.5; EDGE_MAX_RATE: f32 = 60.0;
    EDGE_MAX_DT: f64 = 0.1;`
  - `pub(crate) fn past_edge(y: f32, top: f32, bottom: f32) -> f32`: `y - top` (negative) above, `y - bottom`
    below, else 0. Exactly on an edge counts as inside, and so does a NaN.
  - `pub(crate) fn edge_rate(past: f32) -> f32`: rows/s, `(EDGE_MIN_RATE + EDGE_RATE_PER_POINT * |past|)
    .min(EDGE_MAX_RATE)`.
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub(crate) struct Room { pub(crate) up: bool, pub(crate) down: bool }`.
  - `#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)] #[must_use] pub(crate) struct EdgeStep { pub(crate) rows:
    i32, pub(crate) repaint: Option<Duration> }`: `rows` negative is up (earlier text).
  - `#[derive(Clone, Copy, Debug, Default, PartialEq)] pub(crate) struct EdgeScroll { carry: f32, last: Option<f64>,
    up: bool }`, with `pub(crate) fn tick(&mut self, past: f32, room: Room, now: f64) -> EdgeStep`.
    - Inside, or no room that way: reset, and return `EdgeStep::default()`.
    - On entry, or when the side changes: one row at once.
    - After that, `carry += rate × clamp(now - last, 0, EDGE_MAX_DT)`, and the whole rows are taken out of it.
    - `repaint` is `Some((1 - carry) / rate s, at least 4 ms)` whenever past an edge with room.
- **Tests** (times are multiples of 0.125 s and `past = -8.0` gives 8 rows/s, so the float sums are exact):
  - `inside_the_view_nothing_scrolls_or_repaints`.
  - `held_past_the_top_scrolls_one_row_at_once_then_at_its_rate`: at t=0 → `-1`, `repaint == Some(125 ms)`; at
    t = 0.125 … 1.0 → `-1` each.
  - `farther_past_scrolls_faster_up_to_the_cap`: `edge_rate` gives 4 at 0, 8 at 8 and 60 at 112, 10 000 and
    `f32::INFINITY`; it never decreases as the distance grows.
  - Adversarial:
    - `a_long_gap_between_frames_scrolls_at_most_a_tenth_of_a_second`: entry at 0, then t=5.0 at `past = -1e4`
      gives `-6`.
    - `with_no_room_that_way_nothing_scrolls_or_repaints`: `Room { up: false, down: true }` at -50 gives nothing.
      When room comes back, one row goes at once.
    - `past_the_bottom_scrolls_down` (rows > 0) and `crossing_to_the_other_edge_starts_again`.
    - `a_clock_that_stands_still_or_goes_back_scrolls_no_more`: no panic, 0 rows, `repaint` still `Some`.
    - `past_edge` at NaN and on each edge gives 0.
  - Breaks: drop `.min(EDGE_MAX_RATE)` (the cap and gap tests fail); drop the `EDGE_MAX_DT` clamp (gap fails).
- [ ] Red (it doesn't compile), implement, run the breaks, `scripts/check.sh`. Commit
      `feat(jetty-ui): an edge auto-scroll rule for drags held past a view's edge` (`Refs #584 #537`).

## Task 3: A terminal selection drag scrolls past the top and bottom (#584)

- **Files:**
  - `crates/jetty-ui/src/pointer.rs`: `Drags.selection` becomes `Option<SelectionDrag>`, with
    `pub(crate) struct SelectionDrag { pub(crate) term: TerminalId, pub(crate) auto: EdgeScroll }` (`Copy`).
    `selection_drag()`, `end_drags`, `end_selection_drag` and `Ended.selection` keep giving the `TerminalId`.
    Add `pub(crate) fn selection_auto(&mut self) -> Option<(TerminalId, &mut EdgeScroll)>`.
  - Create `crates/jetty-ui/src/app/pointer/select_drag.rs`, with:
    - `fn extend_selection(&mut self, term, pos)`, which is `moved`'s branch moved here;
    - `pub(super) fn auto_scroll_selection(&mut self, time: f64)`.
  - `app/pointer.rs`: `mod select_drag;`; `moved` calls `extend_selection`; `pointer` calls
    `auto_scroll_selection(time)` after the event loop. Add one module-doc sentence.
  - `app/pointer_tests/edge_scroll.rs` (+ `mod edge_scroll;` in `pointer_tests.rs`), and `docs/user/keyboard.md`
    (Mouse: "Hold the pointer above or below the pane while dragging to keep scrolling; the farther, the faster.").
- **Requirement (`auto_scroll_selection`):**
  1. With a selection drag, a pane for its terminal (`inner_of`) and an `interact_pos`, compute
     `past = past_edge(pos.y, grid.top(), grid.bottom())`.
  2. The room comes from `mirror.term(term)`.
  3. `tick`. Rows ≠ 0 → `self.scroll(term, Some(-rows))`.
  4. Past ≠ 0 → `extend_selection(term, pos)`.
  5. `repaint` → `ctx.request_repaint_after`.
- **Tests** (`pointer_tests/edge_scroll.rs`). State: `stacked_with_panel()`, then give terminal 1
  `term_view(80, 24, 100, offset)` through `mirror.term_mut` (as `a_triple_click_on_a_partly_evicted_line_starts_at_oldest`
  does). Its `row_starts` are lines `100 - offset + r`, through a file-local `show_at(app, offset)`, called before
  the press. Press with `press_at(cell_point(&app, 5, 3))` (terminal 1's cell; line 103 at offset 0); move with `FrameIn::new(vec![PointerMoved(p)])`; idle frames are
  `FrameIn::idle().after(0.125)`. Read sends with `take_sent`, and repaints with
  `viewport_output[&ViewportId::ROOT].repaint_delay`.
  - `a_drag_held_above_the_top_keeps_scrolling_back`: `p = (x, grid1.top() - 8)`, then 4 idle frames. Every
    `Scroll` goes to terminal 1 with `delta > 0`, and the deltas sum to a value in `4..=5`. Each held frame's
    `repaint_delay <= 125 ms`.
  - `the_head_follows_the_rows_the_server_scrolls_in`: after the drag, `show_at(app, 3)`, then one idle frame. The
    head is `Pos::new(Primary, 97, col)` and the anchor is unchanged (line 103). `release_at(p)` sends one
    `SelectRange` starting at line 97.
  - Adversarial:
    - `at_the_live_screen_a_drag_below_scrolls_nothing`: offset 0, dragged to `grid1.bottom() + 20` (over terminal
      2). No `Scroll`, and the next idle frame has `repaint_delay == Duration::MAX`.
    - `scrolled_back_a_drag_below_scrolls_toward_live`: offset 10 → every delta < 0, and none goes to terminal 2.
    - `with_no_scrollback_nothing_scrolls`: history 0.
    - `back_inside_or_released_or_lost_it_stops`: three runs (move back inside, `release_at` past the edge,
      `lose_release` past the edge). After each: no `Scroll` in 3 idle frames, and the last `repaint_delay` is MAX.
    - `the_pointer_leaving_the_window_keeps_it_scrolling`: an `Event::PointerGone` after the move, then idle frames
      still scroll.
    - `a_dialog_opening_mid_drag_ends_it`: `open_dialog(Dialog::About)` + `show_dialog` → no `Scroll`.
    - `farther_is_faster`: the 4-frame sum at `top - 100` is greater than at `top - 8`.
    - `a_program_reporting_the_mouse_gets_the_drag`: terminal 1 in `MouseMode::Drag` → no `Scroll`. With Shift
      held, it is a selection and it scrolls.
  - Breaks: `tick` gets `Room { up: true, down: true }` (live-screen test fails); no `request_repaint_after`
    (held-frame repaint fails); `hover_pos` for `interact_pos` (PointerGone test fails).
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit
      `feat(jetty-ui): a selection dragged past a pane's edge keeps scrolling` (`Refs #584`).

## Task 4: The activity output's drag keeps scrolling past its edge (#537)

- **Files:** `app/activity/output/state.rs` (field `auto: EdgeScroll`), `output/selection.rs` (the drag
  branch: extract `fn drag_head(...)` so `select` stays under ~60 lines; module doc), `output.rs` (module-doc lines
  14-20), `output/tests/selection.rs`.
- **Requirement:**
  1. In the content coordinates `select` already uses: `past = past_edge(p.y, view.top(), view.bottom())`.
     `Room { up: view.top() > 0.0, down: view.bottom() < resp.rect.height() }`.
  2. `tick(past, room, ui.input(|i| i.time))`. Rows ≠ 0 →
     `ui.scroll_with_delta_animation(vec2(0.0, -rows as f32 * state.row_h), ScrollAnimation::none())`.
  3. The head is located at the clamped point as today. `repaint` → `ui.ctx().request_repaint_after`.
  4. `scroll_to_rect` goes. `auto` resets on a press and when the drag ends.
- **Tests** (`Out`, `lines(2000, 3)`, width 560):
  - `a_drag_held_below_the_view_keeps_scrolling`: press at `middle()`, move to `(x, view().bottom() + 8)`, then 10
    frames with no events. `line_in_view` grows every frame, and by at least 8 lines over the 10 frames. Each held
    frame's `repaint_delay < 1 s`. Release there. `Event::Copy` copies `all[from..e]`, where `from` is the press's
    byte and `e` lies in a line that was below the view at the press. The frame after the release has
    `repaint_delay == Duration::MAX`.
  - `a_drag_held_above_scrolls_back_to_the_start_and_then_rests`: `wheel` to the end first. Held above the view, a
    bounded loop (400 frames) reaches line 1. The next frame's `repaint_delay` is MAX (no room up).
  - Adversarial:
    - back inside the view → no more scrolling;
    - beside the view (x outside, y inside) → none;
    - `PointerGone` while held below → it still scrolls;
    - a single short output (no scroll room) held below → MAX at once.
  - Break: drop `request_repaint_after` (the held-frame repaint fails).
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `feat(jetty-ui): an activity output's selection drag keeps scrolling past its edge` (`Refs #537 #584`).

## Task 5: A click in a dialog leaves an activity selection (#579)

- **Files:** `output.rs` (`keys` → `input`, docs), `output/selection.rs`, `app/activity.rs:171-175`
  (`let input = !covers_panes(self.input_owner());`, through `super::pointer::covers_panes`), the
  `begin_frame(…, true)` call in `output/tests.rs`. Create `app/activity_tests/selection.rs`, with
  `mod selection;` in `activity_tests.rs`.
- **Requirement:** with `!input`, a press ends nothing, and Escape and copy act on nothing (as today). A drag in
  progress ends as its release would: `dragging = false`, an unsettled selection gives one
  `TextSelectionSettled`, and the selection stays.
- **Tests** (`activity_tests/selection.rs`). State: `selected_activity_output()`, a copy of the helper in
  `settings_dialog/tests/shortcuts.rs:850` (that file is settings-dialog's; the closing task folds the two).
  It uses `window(1600.0, 1000.0)` from `test_support`.
  - `a_click_in_a_dialog_leaves_an_activity_selection`: `open_dialog(Dialog::About)`, `show_dialog`,
    `click_dialog(dialog_rect(&app).center())`, then `has_selection()`. Break: drop the gate on the press clear.
  - Adversarial:
    - a press outside the dialog, over the output, while it is open → kept;
    - after `close_a_dialog_over(p, false)` (#503's first frame), a press at `p` on terminal 2 → ended;
    - after the dialog closes, a press on terminal 2 → ended;
    - a drag in the output held when the dialog opens → one `TextSelectionSettled`, the selection kept, and later
      motion moves no head;
    - the Overview open (if `draw_activity_panels` still runs under it; else record a ruling) → a click in it keeps
      the selection.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-ui): a click in a dialog leaves an activity output's selection` (`Refs #579`).

## Task 6: The Copy command copies an activity selection (#537)

- **Files:** `output.rs` (`has_selection` loses `#[cfg(test)]`; add `pub(in crate::app) fn selection(&self) ->
  Option<((TerminalId, u64), Range<usize>)>`, non-empty only), `app/requests.rs` (`copy`), `app/command.rs`
  (`has_selection: self.selection.is_some() || self.activity_outputs.has_selection()`), `app/select_mode.rs`
  (`enter_select_mode` calls `self.activity_outputs.end_selection()`, a new fn that clears every output's
  selection and drag), `activity_tests/selection.rs`, `docs/user/agents.md` (one sentence: drag to select an
  output; Ctrl+Shift+C copies it).
- **Requirement (`copy`):** when `selection()` is `Some((id, r))` and
  `mirror.activity_panels().get(&id.0)?.output(id.1)?.get(r)` is `Some(t)`, call `ctx.copy_text(t.to_owned())` and
  send nothing. Otherwise copy the terminal selection as today.
- **Tests:**
  - `the_copy_command_copies_an_activity_selection`: the `CopyText` after `run(Command::Copy)` equals the one
    `Event::Copy` gives, is non-empty, and no `SelectRange` is sent. The Ctrl+Shift+C chord does the same.
  - `an_activity_selection_alone_enables_copy`: `window_facts().has_selection`.
  - Adversarial:
    - a terminal selection made first, then the activity one → Copy copies the activity text;
    - `enter_select_mode(term(2))` → `!has_selection()`, and Copy sends `SelectRange`;
    - the row collapsed (`activity_panel_mut(term).toggle(1)`) before Copy → no `CopyText`, no panic;
    - no selection anywhere → nothing.
  - `ctrl_c_with_an_activity_selection_copies_it_and_still_reaches_the_terminal`: pins Task 0's answer. If Task 0
    found otherwise, pin what it found and record a ruling.
  - Break: `copy` skips the activity branch.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `feat(jetty-ui): the Copy command copies an activity output's selection` (`Refs #537`).

## Task 7: The newline mark at a chunk join, and the #537 test gaps

- **Files:** `output.rs` (the draw loop), `output/selection.rs` (`fn join_mark(chunks, i, selected) -> bool`),
  `output/tests/selection.rs`.
- **Tests:**
  - `a_selection_across_a_chunk_join_marks_the_newline`. State: `a_selection_across_two_chunks_copies_both_parts`'s.
    There is a filled rect in `visuals.selection.bg_fill`, as wide as half the first chunk's last row height, with
    its left at that row's right end.
    - Adversarial: a selection ending at `chunks[0].bytes.end` (before the newline) → none; one starting at
      `chunks[1].bytes.start` → none; across a cut long line (`words(LINE_CUT_BYTES + 100)`) → none.
    - Break: `join_mark` always false.
  - `a_triple_click_selects_the_line`: three presses 0.1 s apart on `line 00003` → `Event::Copy` copies that line,
    without its newline.
  - `escape_ends_the_selection`: after a drag, Escape → `Event::Copy` copies nothing. Escape mid-drag: later motion
    selects nothing.
  - `a_multibyte_selection_copies_whole_characters`: lines of `"héllo wörld 日本語 🎉"`. A drag from inside `日`
    to past `🎉` copies a slice that starts and ends on character boundaries and equals `all[from..to]`. A
    double-click on `本` selects `日本語`. Across the cut of `"é".repeat(LINE_CUT_BYTES + 10)`, the copy is the exact
    slice.
  - Each gap test is new coverage of shipped behaviour. Show each failing once against a named break (Escape not
    read; `line_at` returning the word), then revert.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit
      `feat(jetty-ui): a selection across an output's chunk join shows its newline` (`Refs #537`).

## Task 8: Close the plan

- [ ] **Follow-ups.** Do now, in this plan's files, what the reviews found that needs no owner decision and takes
      half a day or less. If settings-dialog has landed (`git log --oneline main -- crates/jetty-ui/src/app/settings_dialog/tests/shortcuts.rs`),
      make `shortcuts.rs` use `activity_tests::selection::selected_activity_output` and delete its copy. If it has
      not landed, file that as an issue.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`, then `git log --oneline <old-base>..main --
      crates/jetty-ui/src/pointer.rs crates/jetty-ui/src/pointer crates/jetty-ui/src/app/pointer.rs crates/jetty-ui/src/app/pointer
      crates/jetty-ui/src/app/activity crates/jetty-ui/src/app/requests.rs crates/jetty-ui/src/app/command.rs
      docs/user/keyboard.md docs/user/agents.md`. Re-read each change against this plan, then rebuild.
- [ ] **Gate:** `scripts/check.sh` green with every count, plus the untouched check. Write "## Ledger of rulings"
      here (base sha, Task 0's counts and answers, each ruling). Commit
      `docs(plans): the drag select plan's ledger of rulings` (`Refs #584`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues** (each with the landed sha):
  - Close #584 and #579 with `gh issue close N --comment "Landed in <sha>: <one line>"`.
  - Close #537. The comment names what landed (auto-scroll, the newline mark, the Copy command, the four test gaps),
    the D16-accepted limits (continuing into another label; the per-frame chunk clone, the 16 KiB row break, the
    one-frame thumb lag), and the issue filed for the rest.
  - File, and record the numbers in the ledger:
    1. "An activity output's selection: keyboard extension, Ctrl+A and accesskit ranges". It needs a
       keyboard-focus design for the output, since those keys are the terminal's today.
    2. "Ctrl+C with an activity selection also reaches the terminal". Give Task 6's pinned facts and recommend that
       the output copy only through the Copy binding (Ctrl+C stays the program's, as in the panes). Owner decision.
    3. "Hand check: drag auto-scroll in a live window": X11 and Wayland motion outside the window, and a maximized
       window's bottom edge (Review Focus 5).
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section:
  - What shipped is in the module docs (`pointer.rs`, `edge_scroll.rs`, `app/pointer.rs`, `output.rs`,
    `output/selection.rs`) and `docs/user/keyboard.md`, `agents.md`. Each residual goes to its issue.
  - `git grep -n 2026-12-14-drag-select` and de-link each hit.
  - Delete the file. Commit `docs(plans): retire the drag select plan`, naming the sha that holds its last version,
    and land it with `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/drag-select` branch. Report the ledger, the counts and the
      issues filed, with Review Focus 5 marked NOT MEASURED.

## Ledger of rulings

Executed 2026-12-15 on `plan/drag-select`, from main c773aa6c, rebased onto 332015a2 before closing.

**Task 0.**
- Base gate at c773aa6c: red in `jetty-server` only, `an_overflowing_window_starts_no_helper` (eof, `tests/overview.rs:1680`), at load average ~40. Run alone it passed 5 of 5. Filed #654.
- Drift f40bc55b..main on the plan's paths: none. Every cite was re-located within two lines of the plan's.
- egui 0.38: `scroll_with_delta_animation`, `ScrollAnimation::none` and egui-winit's `is_copy_command = command_only() && C` hold as the plan says. The plan's `interact_pos` claim does not hold (R6).
- Copy, measured: Ctrl+C with an activity selection gives a `CopyText` of the selection, and also sends `ClientMsg::Key` press and release (Ctrl) to the focused terminal. Ctrl+Shift+C gave no `CopyText` and sent nothing.

**Gates.** Each task's full `scripts/check.sh` ran in a detached gate worktree at the task's head (R4), all exit 0:
- t1: Passed 6586, Failed 0
- t2: 6597 / 0
- t3: 6607 / 0
- t4: 6614 / 0
- t5: 6622 / 0
- t6: 6635 / 0
- rebased head 0cbce163: 6667 / 0
- fix-wave head: c7b79b52, 6670 / 0

The t7 run is not counted: the rebased run checked out a new head in the same gate worktree while t7 was still running. The rebased run covers the same commits.

**Rulings** (each: the ruling, why, and the cost if wrong):
- R1. Task 4's held-below test holds at +32 pt (2 rows a frame) and the held-above test at ≥112 pt. Why: at +8 the rate is 0.8 rows a frame, so "grows every frame" cannot hold. Cost: test distances only.
- R2. The closing task's helper fold edits `settings_dialog/tests/shortcuts.rs` despite the untouched list. Why: it is the owner's directive. Cost: a test import.
- R3. We proceeded past the red base gate. Why: a load flake in jetty-server, filed as #654. Cost: none if the flake is real.
- R4. Per-task full gates ran in a detached gate worktree with its own target directory, overlapping the next task. Why: an hour per gate under load. Cost: a failure is found one task later.
- R5. `EDGE_MAX_DT = 0.25 s` (= 1 / `EDGE_MIN_RATE`), not 0.1. Why: with 0.1, every self-paced frame under 10 rows/s is clamped, so a held drag runs at about half its rate. Cost: a stalled frame scrolls up to 15 rows, not 6.
- R6. egui 0.38 clears `interact_pos` the pass after `PointerGone` (`input_state/mod.rs:1136`). So both drags remember the last pointer position and read `interact_pos().or(last)`. Cost: one field each.
- R7. Task 3's stop test holds 8 idle frames before asserting `repaint_delay` is MAX. Why: egui's own fades over the tab bar repaint for 5 frames. Cost: a longer test.
- R8. The output's `ScrollArea` is `.animated(false)`. Why: egui applies an animated delta a pass late, losing the heights correction. The wheel is unaffected. Cost: a future animated `scroll_to` on the output would jump.
- R9. MAX assertions start after one settle frame. Why: egui repaints an input frame and the frame after it by itself. Cost: one frame in tests.
- R10. The output treats the panes as covered if they were covered at the frame's start or are now (a bool noted in `app/frame.rs`). Why: an Escape that closed the Overview also ended the selection behind it. Cost: in the frame a cover ends, that frame's input stays the cover's.
- R11. `OutputCache::selected_text` checks the fetch number. Why: a refetch answered before the redraw then copies nothing, not wrong bytes. Cost: none.
- R12. Select All also ends an activity selection, as select mode does, so the selection made last is the one copied. Cost: one line, if the owner disagrees.
- R13. The Copy command copies through `set_clipboard`, as the terminal's copy does. Why: the same `CopyText`, and the text also survives an upgrade relaunch. Cost: none.
- R14. Three things left as they are:
  - the two remembered pointer positions stay separate;
  - the `room` shadowing in `drag_head`;
  - an Escape that leaves menu mode over the panes also ends an activity selection, as Escape does everywhere uncovered.

  Cost: cosmetic.

**Deviations accepted from the reviews:**
- New test files kept under §1.3: `pointer_tests/edge_scroll.rs`, `output/tests/{edge_scroll,gaps}.rs`, `activity_tests/{selection,copy}.rs`.
- The output's room checks have half a point of slack, so the rule rests at an end that f32 rounds an ulp short.
- `window_facts().has_selection` counts only a non-empty, readable activity selection.
- The multibyte cut test uses `"x"` + `"é"` × (`LINE_CUT_BYTES` + 10), because the plan's string made two identical chunks.

**Follow-ups done before landing (from the final review):**
- Select All ends a held selection drag, and a drag only re-heads its own terminal's selection.
- A window focus loss ends an output's drag.
- `docs/user/agents.md` names the output's edge auto-scroll.
- The duplicated activity-selection test helpers in `shortcuts.rs` are folded into `activity_tests`.
