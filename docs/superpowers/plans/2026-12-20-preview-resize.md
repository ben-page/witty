# Preview Resize Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Typing in the Overview's preview resizes its terminal to the preview box. The size stays with
whatever used the terminal last. The terminal's own window takes it back when the window is in use, and
until then draws the terminal at its real size, anchored bottom-left.

**Architecture:** No new wire messages. The server accepts `ClientMsg::Resize` from a window that previews
the terminal. It orders resizes per terminal by when the router received them, separately from the scroll
turn. Each client decides when to send from the terminal's current size: the preview before input, and a
pane through `ResizeTracker`, which now holds back or takes back. A pane whose terminal differs in size from
the pane draws and hit-tests through one anchored rect.

**Tech Stack:** Rust, egui/egui-wgpu, the witty-server router and session threads, witty-protocol.

**Spec:** `docs/superpowers/specs/2026-12-20-preview-resize-design.md` (read it first; it explains each
rule's reason).

## Global Constraints

- Follow `docs/rules/core.md` and `docs/engineering/standards.md`. Use TDD. Run `scripts/check.sh` before each
  code commit. Use Conventional Commits scoped by crate. Stage by path. Add no co-author or generated-by lines.
- Add no new wire messages. Bump `PROTO_VERSION` (49 at time of writing; read the current value) by one.
  Keep `SUPPORTED_PROTOS` at `[PROTO_VERSION]`. Add no compatibility code.
- Anti-goal: any resize caused by looking (selecting a row, hovering, moving the keyboard into the preview,
  opening the Overview).
- Anti-goal: two windows trading a terminal's size back and forth without the user moving focus.
- Anti-goal: freezing or hiding a terminal's live output in its own window.
- Out of scope: #394 (the reflow cost), and any label on a pane whose terminal is sized elsewhere.
- Number the new ADR when the branch lands (next free number in `docs/adr/`).
- GUI checks follow `docs/rules/process/gui-checks.md`: a sandboxed server, never the owner's live one.
- This plan's claims about the code were true on 2026-12-20 (`2b481c08f`). Pre-flight: check each file and
  symbol named here before Task 1 and record any differences in the ledger.

## Review Focus

1. **A terminal whose size equals its pane's must not move.** Today a grid draws top-left with a sub-cell
   remainder at the bottom and right. Anchoring bottom-left only when sizes differ keeps every normal pane
   exactly where it is. (Task 4 test `an_equal_size_is_drawn_where_it_is_today`.)
2. **Pointer actions in an anchored pane hit the cell under the pointer**: clicks, selection, links and the
   input method's caret. (Task 4 test `a_click_in_an_anchored_pane_hits_the_cell_under_it`.)
3. **A server that does not apply the exact size asked must not cause a resend every frame.** (Task 3 test
   `a_size_the_server_did_not_apply_is_not_asked_again`.)
4. **A late resize from a window that has been overtaken must not undo a newer one.** That holds across two
   session threads. (Task 1 test `a_later_resize_wins_whatever_order_they_run_in`.)
5. **A tiny preview box never sends a degenerate size** (0 columns or rows). (Task 2 test
   `a_preview_with_no_room_sends_no_size`.)

---

### Task 1: The server takes a preview's resize, last one received wins

**Files:**
- Modify: `crates/witty-server/src/term_op.rs` (`OpTurn`, `TermOp::ready`, the module doc)
- Modify: `crates/witty-server/src/router/commands.rs` (`term_op` for `TermAct::Resize`, the doc near
  `ClientMsg::Resize`)
- Modify: `crates/witty-server/src/router/terminals/turn.rs` (`op`, which builds the op)
- Modify: `crates/witty-server/src/router/observers.rs` (an empty window's `Resize`)
- Modify: `crates/witty-protocol/src/lib.rs` (`PROTO_VERSION`, the doc that says a preview never resizes)
- Test: `crates/witty-server/tests/overview.rs`, `crates/witty-server/src/term_op/tests.rs`

**Interfaces:**
- Produces: `OpTurn::stamp_resize(&self) -> u64`, called by the router when it builds a resize op. It
  returns a per-terminal sequence that rises by one per call.
- Produces: `OpTurn::resize_ready(&self, seq: u64) -> Ready`, asked under the terminal's lock. It returns
  `Wait` while paused, `Gone` when a resize with a higher `seq` already ran, and `Run` otherwise, and it
  records `seq` as run when it returns `Run`.
- Produces: a resize `TermOp` carries its `seq`. `TermOp::ready` asks `resize_ready` for a resize and
  `ready(window)` for every other act. Scrolls keep the holder turn unchanged.

- [ ] **Step 1: Write the failing tests**

In `crates/witty-server/tests/overview.rs`, reverse two ADR-0043 tests under new names. Reuse their state
setup: a terminal shown in window A and previewed from window B, and one no window shows.
- `a_preview_resize_of_a_shown_terminal_applies`: B previews A's terminal and sends `Resize { 60, 20 }`.
  The terminal's size becomes `(60, 20)`.
- `a_preview_resize_of_a_terminal_no_window_shows_applies`: same, for a terminal no window shows.
- `an_empty_windows_preview_resize_applies`: an empty window previews the terminal and sends a resize. Find
  the state in the empty-window preview tests in the same file.
- Keep `a_resize_of_a_terminal_not_previewed_is_still_dropped` as it is: B resizes a terminal it neither
  shows nor previews, and nothing changes.

In `crates/witty-server/src/term_op/tests.rs` (reuse the turn fixtures there):
- `a_later_resize_wins_whatever_order_they_run_in`: stamp two resizes (seq 1 from window A, seq 2 from
  window B). Run seq 2, then ask for seq 1. `resize_ready(1) == Ready::Gone` and the size is seq 2's.
- `a_resize_runs_for_a_window_without_the_turn`: `held_by(A)`; a resize from B with a fresh seq gives
  `Ready::Run`.
- `scrolls_keep_the_holders_turn`: `held_by(A)`; a scroll from B gives `Ready::Gone`. This is today's
  behaviour and must not change.
- `a_paused_resize_waits`: `pause()`; `resize_ready(seq) == Ready::Wait`, and after `resume()` it gives
  `Run`.

- [ ] **Step 2: Run them and see the new ones fail**

Run: `cargo test -p witty-server --test overview preview_resize` and `cargo test -p witty-server term_op`.
Expected: the reversed and new tests FAIL (the resize is dropped, or `stamp_resize` is undefined). The kept
tests pass.

- [ ] **Step 3: Implement**

- In `term_op` (`commands.rs`), a `TermAct::Resize` is allowed when `shown_to(w, t)` finds the terminal.
  That covers both the window's workspace and its preview. Every other act keeps `owned`.
- The router stamps the seq at dispatch, in message order.
- In `empty_window_command` (`observers.rs`), handle `ClientMsg::Resize` the same way: allowed when the
  window previews the terminal. Remove it from `observer_command`'s ignored list. Check first how an empty
  window's preview `Key` and `Text` reach `shown_to`, and route `Resize` the same way.
- Before relying on `resize_ready`'s record, check that every caller of `TermOp::ready` runs the op when it
  gets `Run`. If one does not, record the seq at the point where the op runs instead.
- Bump `PROTO_VERSION` by one. Read ADR-0012 for what else a bump requires (for example golden or handshake
  tests) and do that.
- Rewrite the docs that state the old rule: `term_op.rs`'s module doc, the comments in `commands.rs` and
  `observers.rs`, and the protocol doc in `lib.rs` (grep `never resize`).

- [ ] **Step 4: Run them and see them pass, then the gate**

Run: the two commands from Step 2, then `scripts/check.sh`.
Expected: all pass. Report the counts ("Passed: N, Failed: 0").

- [ ] **Step 5: Commit**

`feat(witty-server,witty-protocol): a preview's resize applies, and the last one received wins`

---

### Task 2: The preview sends its size before the first input that needs it

**Files:**
- Modify: `crates/witty-ui/src/overview/preview_state.rs` (keeps the fit and the terminal's size from
  `sync_shown`; the module doc)
- Modify: `crates/witty-ui/src/overview/preview_state/typing.rs` (`type_text`, `finish_frame`'s `Key`, the
  paste effect)
- Modify: `crates/witty-ui/src/app/overview.rs` (module doc: "nothing here sends `Mouse` or `Resize`")
- Test: `crates/witty-ui/src/app/overview_tests.rs`, `crates/witty-ui/src/overview/overlay_tests.rs`

**Interfaces:**
- Consumes: nothing from Task 1 at compile time. At runtime it relies on the server applying the resize.
- Produces: `PreviewState::size_before_input(&mut self, effects: &mut Vec<Effect>)`. It pushes
  `Effect::Send(ClientMsg::Resize { term, cols, rows })` when the last fit differs from the previewed
  terminal's current size (`TermView::grid` columns and rows) and that size was not already asked for this
  terminal. Only `sync_shown` sets the fit.

- [ ] **Step 1: Write the failing tests**

In `app/overview_tests.rs`, reuse `with_preview`, `move_keyboard(&mut app, KeyboardAt::Preview)`,
`size_msgs`, `resize` and `take_sent`. The previewed terminal must be wider than the box, as in
`typing_past_the_edge_of_a_focused_preview_keeps_the_cursor_in_the_box`.
- Keep `focusing_the_preview_sends_no_resize` unchanged.
- `typing_in_the_preview_resizes_its_terminal_to_the_box`: type one key. The sent messages hold
  `Resize { term, cols, rows }` with the box's fit, before the `Key`.
- `typing_again_sends_no_second_resize`: type two keys in separate frames, before any update arrives. There
  is exactly one `Resize`.
- `pasting_into_the_preview_resizes_first`: paste through the preview. The `Resize` comes before the paste
  (or before the paste dialog shows).
- `typing_into_a_preview_that_already_fits_sends_no_resize`: the terminal's size equals the fit. There is no
  `Resize`.
- `a_preview_box_that_grows_while_typing_resizes_again`: type, deliver the update at the new size, enlarge
  the window, type again. There is a second `Resize` with the new fit.
- `a_preview_with_no_room_sends_no_size`: the preview is not drawn (`set_drawn(false)`). Typing sends no
  `Resize`, and no `Resize` with 0 columns or rows is ever sent.
- In `overview/overlay_tests.rs`, `overlay_never_sends_resize` becomes `overlay_sends_resize_only_before_input`.
  Opening, selecting rows and moving the keyboard send none.

- [ ] **Step 2: Run them and see the new ones fail**

Run: `cargo test -p witty-ui overview`.
Expected: the new tests FAIL (no `Resize` sent). `focusing_the_preview_sends_no_resize` passes.

- [ ] **Step 3: Implement `size_before_input`, and call it before every `Key`, `Text` and paste effect the preview pushes**

Forget "already asked" when the previewed terminal changes, and when an update shows a new size.

- [ ] **Step 4: Run them and see them pass, then the gate**

Run: `cargo test -p witty-ui overview`, then `scripts/check.sh`. Report the counts.

- [ ] **Step 5: Commit**

`feat(witty-ui): typing in the Overview's preview resizes its terminal to the box`

---

### Task 3: A pane holds back when its terminal was sized elsewhere, and takes it back in use

**Files:**
- Modify: `crates/witty-ui/src/term_view.rs` (`ResizeTracker`)
- Modify: `crates/witty-ui/src/mirror.rs` (`resize_changed`)
- Modify: `crates/witty-ui/src/app/panes.rs` (`pane_widgets`' resize send, and its doc)
- Test: `crates/witty-ui/src/term_view/tests.rs`, plus a new `crates/witty-ui/src/app/pane_size_tests.rs`
  (wire it in the way `overview_room_tests.rs` is)

**Interfaces:**
- Produces: `ResizeTracker::to_send(&mut self, term: TerminalId, pane: (u16, u16), now: Option<(u16, u16)>, in_use: bool) -> Option<(u16, u16)>`.
  This replaces `changed`. `now` is the terminal's current size from the mirror's view (`None` before the
  first update). It returns the size to send and records what it asked. The rules, from the spec:
  - If the terminal is at the size this window last sent (or `now` is `None`), send when `pane` differs from
    that size, as today.
  - If the terminal is at another size (something else resized it), do not send when not in use; keep
    `pane` as wanted.
  - When in use and `now != pane`, send `pane` once per distinct `now`. Do not repeat while `now` stays the
    same.
- Produces: `Mirror::size_to_send(&mut self, term: TerminalId, pane: (u16, u16), in_use: bool) -> Option<(u16, u16)>`,
  which reads `now` from its view. It replaces `resize_changed`.

- [ ] **Step 1: Write the failing unit tests**

In `term_view/tests.rs`, beside `resize_is_sent_once_per_change`:
- `a_first_size_is_sent`: `to_send(t, (80,24), None, false) == Some((80,24))`.
- `an_unchanged_size_is_not_sent`: after that, `to_send(t, (80,24), Some((80,24)), false) == None`.
- `an_unfocused_window_sends_its_own_change`: `now == last sent (80,24)`, pane `(100,30)`, not in use gives
  `Some((100,30))`.
- `a_size_taken_elsewhere_is_left_alone_when_not_in_use`: last sent `(80,24)`, `now` `(60,20)`, pane
  `(100,30)`, not in use gives `None`.
- `a_window_in_use_takes_its_size_back_once`: same, in use, gives `Some((100,30))`. Asked again with the
  same `now` gives `None`.
- `a_second_takeover_is_taken_back_again`: after that, `now` `(50,18)`, in use, gives `Some((100,30))`.
- `a_size_the_server_did_not_apply_is_not_asked_again`: in use, sent `(100,30)`, `now` stays `(99,30)` over
  many calls. The calls after the first give `None`.
- `clear` and `retain` still forget a terminal (keep those tests).

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p witty-ui term_view`. Expected: FAIL (`to_send` undefined).

- [ ] **Step 3: Implement `to_send` and `Mirror::size_to_send`; switch `pane_widgets` to them**

Compute `in_use` in `pane_widgets` from three things: the window is focused, the Overview is closed, and
the pane belongs to the active tab or the shown scratch terminal. Find how the window knows it is focused
(it already sends `ClientMsg::WindowFocused`) and how `tab_panes` differs from `nth_pane`, then record the
choice in the ledger.

- [ ] **Step 4: Write the app tests**

In `app/pane_size_tests.rs`, reuse the window-with-split fixtures that `overview_tests.rs` uses (`split`,
`pane_size`, `size_msgs`). Deliver a `TermUpdate` at another size to stand for a preview's resize.
- `a_window_in_use_takes_its_size_back`: focused, Overview closed, the update shrinks terminal 1. The next
  frame sends `resize(term(1), pane_size(term(1)))`.
- `an_unfocused_window_leaves_a_taken_size_alone`: same, unfocused. Nothing is sent. Focusing the window
  sends it.
- `a_window_with_the_overview_open_takes_nothing_back`: focused, Overview open, the update shrinks
  terminal 1, then the split moves. Terminal 2's size goes out, terminal 1's does not. Keep
  `the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed` passing for a terminal that was not
  taken.
- `an_unfocused_window_keeps_sending_its_own_changes`: unfocused, nothing taken, the window resizes. Both
  sizes go out.

- [ ] **Step 5: Run everything, then the gate**

Run: `cargo test -p witty-ui`, then `scripts/check.sh`. Report the counts.

- [ ] **Step 6: Commit**

`feat(witty-ui): a pane takes its terminal's size back only while its window is in use`

---

### Task 4: A pane draws a terminal of another size anchored bottom-left

**Files:**
- Modify: `crates/witty-ui/src/term_view.rs` (or a new child module beside the pane-size helpers, if that
  file is near the size limit)
- Modify: `crates/witty-ui/src/app/panes.rs` (the paint callback rect and its clip), and every place that
  maps the pointer or a cell to a point in a pane (Step 3 finds them)
- Test: `crates/witty-ui/src/term_view/tests.rs`, `crates/witty-ui/src/app/pane_size_tests.rs`

**Interfaces:**
- Consumes: `PaneRect { term, grid, outer }` from `Mirror::nth_pane` and `tab_panes`.
- Produces: `pub(crate) fn drawn_rect(pane: egui::Rect, pane_dims: (u16, u16), term_dims: (u16, u16), cell_pt: (f32, f32)) -> egui::Rect`.
  When `term_dims == pane_dims` it returns `pane` unchanged. Otherwise it returns a rect of
  `term_dims × cell_pt` whose bottom-left corner is the pane's bottom-left. It extends above or to the right
  of the pane when the terminal is larger.

- [ ] **Step 1: Write the failing tests**

In `term_view/tests.rs`, with cell `(8.0, 16.0)` and a pane at `(0,0)-(805,390)` (`pane_dims` `(100,24)`,
which leaves sub-cell slack):
- `an_equal_size_is_drawn_where_it_is_today`: `term_dims == pane_dims` returns the pane rect exactly.
- `a_smaller_terminal_sits_bottom_left`: `term_dims` `(60,20)` returns `min (0, 70)`, `max (480, 390)`.
- `a_larger_terminal_shows_its_bottom_rows_and_left_columns`: `(120,30)` returns `min (0, -90)`,
  `max (960, 390)`.
- `a_narrower_taller_terminal_anchors_both_ways`: `(60,30)` returns `min (0,-90)`, `max (480,390)`.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test -p witty-ui drawn_rect`, or the names above. Expected: FAIL (undefined).

- [ ] **Step 3: Find every user of a pane's grid rect**

Run: `git grep -n -E '\.grid\b|nth_pane|tab_panes' crates/witty-ui/src`. Sort each hit into one of two
groups and record the list in the ledger:
- **sizing**: computes the size to send. It keeps `PaneRect::grid`.
- **drawing or mapping**: paint, pointer to cell, cell to point, the scrollbar, search highlights, the link
  pill, the IME caret, select mode. It uses `drawn_rect`.

- [ ] **Step 4: Implement `drawn_rect` and switch every drawing or mapping user**

The paint callback uses `drawn_rect`, clipped to `PaneRect::grid` so a larger terminal is cut at the pane's
edge. Check in egui-wgpu's docs, through Context7 for the pinned version, that a paint callback's scissor is
its clip rect and its viewport is the callback rect. If it is not, clip another way and record how. The
`viewport_px` passed to `prepare` must be the drawn rect's size.

- [ ] **Step 5: Write the app tests**

In `app/pane_size_tests.rs`, with terminal 1 updated to a smaller size than its pane and the window not in
use:
- `a_smaller_terminal_paints_bottom_left`: `callback_rects` (`app/test_support/frame.rs`) holds the
  `drawn_rect` for terminal 1.
- `a_click_in_an_anchored_pane_hits_the_cell_under_it`: click the point of cell `(2, 1)` of the drawn rect
  in a terminal that reads the mouse. The sent `Mouse` names column 2, row 1. Do the same for a selection
  drag if the selection maps separately.

- [ ] **Step 6: Run everything, then the gate**

Run: `cargo test -p witty-ui`, then `scripts/check.sh`. Report the counts.

- [ ] **Step 7: Commit**

`feat(witty-ui): a pane draws a terminal of another size bottom-left`

---

### Task 5: Record the decision and check it in a window

**Files:**
- Create: `docs/adr/NNNN-typing-in-a-preview-resizes-its-terminal.md` (number at landing)
- Modify: `docs/adr/0043-a-preview-never-resizes-the-terminal-it-shows.md` (status line only: "Superseded
  by ADR-NNNN")
- Modify: `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` and `docs/user/notifications-and-tray.md`
  (the preview text)
- Modify: the module docs still saying a preview never resizes. Run `git grep -n 'never resize'` and fix each
  live hit outside accepted ADR bodies and specs.

- [ ] **Step 1: Write the ADR**

Use `docs/adr/0000-template.md`. Context: ADR-0043 and the three costs, as the spec weighs them. Decision:
the spec's "What the user sees" and "Decided". Alternatives: the spec's rejected approaches. Consequences:
the protocol bump, `OpTurn::resize_ready`, `ResizeTracker::to_send`, `drawn_rect`, and the test names from
Tasks 1 to 4.

- [ ] **Step 2: Update the status line, the product spec, the user doc and the module docs**

Then run `git grep -n 'never resize'` again. Every remaining hit is an ADR or spec record.

- [ ] **Step 3: GUI check**

Follow `docs/rules/process/gui-checks.md` (sandboxed server and XDG dirs, branch build). In one window,
open a terminal wider than the Overview's preview box. Run something that redraws on resize (`htop` or
`vim`). From a second window's Overview, type into it. Screenshot:
1. the preview, now uncropped;
2. the first window, showing the terminal bottom-left;
3. the first window after focusing it, back to full size.

Confirm that opening the Overview and selecting the row sent no resize (see the server log, or the program
not redrawing). Name the screenshots in the ledger.

- [ ] **Step 4: Commit**

`docs(adr): typing in the Overview's preview resizes its terminal`

---

### Closing

- Rebase onto `main`, rebuild, and run `scripts/check.sh` again. Then land with `scripts/land.sh` and report
  the sha it prints.
- Retire this plan and its spec in the same session (`docs/rules/process/specs-and-plans.md`, "Retiring").
  Then remove the worktree and branch.
- Report the ledger of rulings to the owner.
