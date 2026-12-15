# VT Rulings Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag (one, not blocking):** #625's ruling reads "a stream that uses a mode the references do not implement … is
reported as a reference gap … not as a lead". This plan reports it as a gap when the mode explains the difference. A
stream that still differs once the mode is neutralized stays a lead, with a note. Why: on `fuzz 1 2000`, 1,191 of
1,484 leads use mode 47, and 1,141 of those still differ without it. The literal reading would hide them all.

**Goal:** The primary screen's saved cursor follows its text through a resize, before and after a server upgrade
(#666). `vt-reference` reports a difference caused only by modes 47, 1047 or 1048 as a reference gap (#625).

**Architecture:**
- jetty-vt: `Grid::resize_cols` relocates a second, passive place (the saved cursor) in the same pass as the live one.
  Its row is signed until both the column and the row change are done; then it is clamped to the screen. The saved
  cursor never affects where text goes.
- jetty-vt `state_vt`: the writer also places the primary's own cursor when the alternate screen is active, because a
  later reflow is anchored to it.
- tools/vt-reference: a would-be lead that uses a gap mode is run again with the mode number replaced by one no engine
  knows. If the difference goes away, the modes caused it.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency, no protocol change.

**Spec:** the issues and their "Owner ruling (2026-12-15)" comments.
- #666: "reflow the primary screen's saved cursors (`?1049` and `ESC 7`) with their text, as kitty does. A saved cursor
  whose text has moved into scrollback goes to the first row of the screen. Update the inventory and
  `docs/engineering/jetty-vt/storage.md` to match."
- #625: "give these streams a class of their own … in its own section of the report, not as a lead. The generator keeps
  emitting those modes, so the fuzz still exercises them, and the class goes into ADR-0059."

**Already done (close or trim at landing):** none. Both were checked live at 9d1090dc.

**Binding:** `docs/engineering/standards.md` §1.3, §2, §3; `docs/engineering/jetty-vt/principles.md`; ADR-0059, ADR-0037.

**Prototyped.** The engine, writer and replay designs below were built in a scratch copy of 9d1090dc. Every expected
screen and cursor value in Tasks 1 to 4 was observed there. Treat them as findings to confirm, not as a reason to skip
a red test.

## Facts the tasks rest on

- **Slots.** There are two saved-cursor slots, `Screen::saved` on each screen (`state/screen.rs:194`). DECSC, `CSI s`,
  `?1048h` and `?1049h` all write the active screen's slot (`ops/cursor.rs`, `ops/altscreen.rs`), and DECSTR writes a
  home save (`ops/reset.rs:46`). So one fix in `ops/resize.rs::resize_screen` covers every form.
- **Today.** `resize_screen` (`ops/resize.rs:29-50`) shifts the saved row by the rows a row change moved, and
  `Cursor::follow_column_resize` (`state/screen.rs:156`) places the column only.
- **Placement.** `Grid::reflow_cols` (`grid/reflow.rs:128`) uses the live cursor to decide which rows are content
  (`used_rows`) and where the screen's top is. Rows below `used_rows` are blank and are not fed to the rewrapper.
- **Handover.** `SavedCursor`'s fields and its written form (`CUP` + `ESC 7`, `state_vt/screen.rs:40`) do not change:
  after a resize it is still a place on the screen. But the writer does not carry the primary's *live* cursor while the
  alternate is active ("nothing observes them", `state-writer.md:42`). A reflow does observe it. The receiver's is left
  on the last row, so every blank row counts as content. Seen: 10 × 6 with vim open, upgraded, then narrowed to 4
  columns pushes three more rows into scrollback than the same terminal without the upgrade. Task 2 fixes it.
- **Corpus.** With the change, every existing corpus case still passes on jetty-vt. But 14 `sources` entries in
  `04-resize.toml` quote the inventory's "Resize: columns" note, and `tools/vt-diff/tests/sources.rs` checks quotes.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Does a saved cursor affect the layout? | No | No. Text goes where it goes without a save. A stale `ESC 7` is common. | Counting its row as content lets a forgotten save push text into scrollback. |
| Text in scrollback: the row | Clamped by rows only | Ruled: first row. Decided after both changes, so text that a combined resize brings back is still followed. | Clamping between the two changes puts the cursor on unrelated text although its own is on screen. |
| Text in scrollback: the column | Kept on a rows-only resize | The column the reflow gives it. A rows-only resize already does this, so one rule serves both. | Column 0 loses a program's chosen column for no gain. |
| Text dropped below the screen (live cursor near the top) | Clamped to the last row | Last row, same column rule. The mirror of the ruling. | – |
| A save on a blank row below all text | Keeps its row | Keeps its distance below the last row of text, clamped to the last row. | Treating it as a text place collapses it onto the last line of text. |
| Pending wrap, and a save past the end of its line | Own rule (`follow_column_resize`) | Exactly the live cursor's rule: the next print's offset. At the new width exactly it is a pending wrap; further right it is the last column, not pending. A save equal to the live cursor stays equal. | Two rules let `ESC 8` land where the live cursor would not. One test changes: `a_saved_pending_wrap_narrowed_below_its_column_stays_pending_at_the_last_column` pinned the old row. |
| Alternate screen | Truncates; row kept | Unchanged, through the same function as its live cursor. | – |
| Leaves the screen in one resize, returns in a later one | – | Not followed: after the first resize it is a place on the first row. The ruling makes it one. | Remembering the text needs a position in `SavedCursor`, which the state writer cannot carry as VT. |
| Primary's live place across an upgrade | Not carried | Carried as a plain `CUP` before `?47h`, without its pending wrap (at most one row of anchoring). | Not carrying it: a resize after an upgrade scrolls the prompt away. Reprinting the cell for the wrap can clear a tab start. |
| #625: what is a gap | Every such stream is a lead | See the flag above: replay with the mode neutralized. | Literal: real bugs hidden. Marking leads "uses 47" without a replay leaves the noise that #625 is about. |
| #625: a jetty-vt panic | Lead | Always a lead, whatever modes the stream uses. | A panic under mode 47 would read as a known gap. |
| #625: how ADR-0059 changes | Accepted | Revised in place (`docs/rules/process/docs-and-rules.md`): status `; revised <date> (#625)`, a new Decision item, a `## Revisions` entry. No superseding ADR, since nothing in it is reversed. | – |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh vt-rulings`, then `cd ~/Solutions/jetty-vt-rulings` or use
  absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate
  can take an hour here: between a task's commits, the touched crates' tests, clippy, fmt and doc are enough. The full
  gate runs at each task's end and in `land.sh`.
- `tools/vt-reference` is outside the gate. Run `scripts/check-vt-reference.sh` at the end of Tasks 3 and 4 and after
  the closing rebase, and report its counts too.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-vt`, `vt-diff`, `vt-reference`, `adr`, `plans`), staged by path, each
  with `Refs #N`.
- No `unwrap`/`expect` outside tests (documented invariants excepted). No sleeps in tests. No per-cell work added to a
  feed: only `resize` and `state_as_vt` change.
- **In flight beside this:** the server lane's handover-exit (`apps/keeper`, `apps/server`, ADR-0031/0055). No source
  file is shared. It moves the bytes Task 2 changes, as opaque bytes. If it edits the same doc, keep edits additive and
  rebase before landing.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end as "## Ledger of rulings".

## Review Focus

1. **A drag is many resizes.** A save whose text leaves the top in one step is on the first row from then on, even if
   the text comes back. With `?1049` this cannot happen: the primary's live cursor equals the save and always stays on
   screen. Pinned by `a_save_that_left_the_screen_stays_with_the_first_row` and the random test's equality check.
2. **A DECSTR home save** follows the text at the top-left as any save does, so a widening that joins that row to
   scrollback can give it a column. It already moved with rows. Nothing special is built; say so in the ledger if a
   reviewer asks.
3. **Columns and rows in one resize** must use one signed row. Pinned by
   `a_save_follows_text_that_a_combined_resize_brings_back`.
4. **A reference starts to implement 47** after a version bump: the replay's premise breaks. Pinned by
   `the_references_ignore_every_gap_mode`.
5. **A bug in jetty-vt's own mode 47 code** shows only as a gap, since no reference can judge it. The corpus cases in
   `04-altscreen.toml` are its check. ADR-0059 says so.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh` and `scripts/check-vt-reference.sh`; stop if either is not green.
      Record both counts.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-vt tools/vt-diff tools/vt-reference docs/engineering
      docs/adr/0059-reference-engines-outside-the-workspace.md`. Adjust tasks with a ruling for each relevant change.
- [ ] Re-locate the cited lines: `grep -rn 'fn resize_screen\|fn resize_cols\|fn reflow_cols\|fn truncate_cols\|fn
      follow_rows_moved\|fn follow_column_resize\|fn write_alternate\|fn write_cup' crates/jetty-vt/src`, and
      `grep -rn 'resize_cols(\|reflow_cols_rewrapping_all(' crates/jetty-vt/src` for every caller.
- [ ] Record `cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml -- fuzz 1 2000`'s counts line
      as the baseline (prototype: 1,484 leads, 319 references differ).

## Task 1: The primary's saved cursor reflows with its text (jetty-vt, #666)

**Files:**
- Modify: `crates/jetty-vt/src/grid/reflow.rs`, `grid/mod.rs` (re-export), `ops/resize.rs`, `state/screen.rs`
- Modify (callers, tests): `grid/testing.rs`, `grid/reflow/tests.rs`, `grid/reflow/tests/rows.rs`,
  `grid/history/tests/positions.rs`, `state/viewport.rs`, `terminal/random.rs`, `tests/ops/save.rs`, `tests/ops/main.rs`
- Create: `grid/reflow/tests/saved.rs`, `crates/jetty-vt/tests/ops/saved_resize.rs`
- Modify (docs): `docs/engineering/vt-inventory.md`, `docs/engineering/jetty-vt/storage.md`,
  `docs/engineering/jetty-vt/architecture.md`, `tools/vt-diff/corpus/04-resize.toml` (quotes only)

**Interfaces (produces):**
- `pub(crate) struct SavedPlace { pub(crate) row: i64, pub(crate) col: u16, pub(crate) pending_wrap: bool }`: the row
  counts from the top of the screen, negative in history, past the last row when dropped.
  `impl From<GridCursor> for SavedPlace`; `fn on_screen(self, rows: u16) -> GridCursor` clamps the row only.
- `pub(crate) struct ColsResized { pub(crate) cursor: GridCursor, pub(crate) saved: Option<SavedPlace> }`.
- `resize_cols(&mut self, cols, how, cursor: GridCursor, saved: Option<GridCursor>, styles) -> ColsResized`;
  `reflow_cols_rewrapping_all` likewise.
- `Cursor::follow_rows_moved` and `Cursor::follow_column_resize` are deleted; `follow_grid` takes the final place.

**The algorithm** (the tests do not settle the second case alone):
- A save on a row `< used`: take its `LineOffset` as the live cursor's is taken, before the history is moved out; find
  its output row with `holding`; its column is the offset past that row's start.
- A save on a row `>= used`: output row = number of output rows + (row − `used`), column = `col + pending_wrap`.
- Both, and the live cursor, share one column rule. `used` and `screen_top` still come from the live cursor alone.
- `resize_screen` adds `RowsResized::moved` to the signed row, then clamps once.

- [ ] **Step 1: Engine tests**, in `tests/ops/saved_resize.rs` with `run`, `feed`, `at`, `rows`, `history_text` from
      `tests/ops/common.rs`. Sizes are cols × rows. Each test restores, then asserts `at` (row, col, pending):

  | Test | Start, input | Resize | Restored with | Expect |
  |---|---|---|---|---|
  | `the_1049_save_follows_its_text_through_a_narrowing` | 10×4 `abcdefgh\r\nprompt\x1b[?1049h` | 5×4 | `\x1b[?1049l` | rows `abcde,fgh,promp,t`; (3, 1, false) |
  | `every_save_form_follows_its_text` (`\x1b7`/`\x1b8`, `\x1b[s`/`\x1b[u`, `?1048h`/`l`) | same text | 5×4 | its restore | (3, 1, false) |
  | `a_save_follows_its_text_through_a_widening` | 5×4, same text and `?1049h` | 10×4 | `\x1b[?1049l` | rows `abcdefgh,prompt,"",""`; (1, 6, false) |
  | `narrowing_and_widening_back_returns_the_save` | 10×4, same | 5×4, 10×4 | `\x1b[?1049l` | (1, 6, false) |
  | `a_save_whose_text_went_to_scrollback_is_on_the_first_row` | 10×3 `abc\x1b7defgh\r\nijklmnop\r\nqrstuvwx` | 4×3 | `\x1b8` | history `abcd,efgh,ijkl`; (0, 3, false) |
  | `a_save_follows_text_that_a_combined_resize_brings_back` | 10×3 `abcdefgh\r\nij\x1b7klmnop\r\nqrstuvwx` | 4×5 | `\x1b8` | rows `efgh,ijkl,mnop,qrst,uvwx`; (1, 2, false) |
  | `a_save_that_left_the_screen_stays_with_the_first_row` | as the scrollback row | 4×3, 4×6 | `\x1b8` | (3, 3, false): row 0 moved down by the three rows pulled back |
  | `a_save_below_the_text_keeps_its_distance` | 10×4 `abcdefgh\x1b[3;3H\x1b7\x1b[1;1H` | 5×4 | `\x1b8` | no history; (3, 2, false) |
  | `a_save_on_a_row_the_resize_dropped_is_on_the_last_row` | 10×3 `abcdefgh\r\nijklmnop\r\nq\x1b7\x1b[H` | 4×3 | `\x1b8` | (2, 1, false) |
  | `a_save_past_its_lines_text_is_clamped` | 10×3 `ab\x1b[1;9H\x1b7\x1b[2;1H` | 5×3 | `\x1b8` | (0, 4, false) |
  | `a_save_just_after_text_of_the_new_width_becomes_a_pending_wrap` | 10×3 `abcde\x1b7\r\n` | 5×3 | `\x1b8` | (0, 4, true) |
  | `a_save_after_a_wide_character_moves_whole` | 6×3 `ab中cd\x1b7\r\n` | 3×3 | `\x1b8` | (1, 1, false) |

  In `save.rs`, rename `a_saved_pending_wrap_narrowed_below_its_column_stays_pending_at_the_last_column` to
  `a_saved_pending_wrap_narrowed_below_its_column_follows_its_text`; it now expects `(1, 2, false)`. Every other test
  in `save.rs`, and `rows_shrink_moves_the_saved_cursor_with_its_row` (`tests/storage.rs`), must pass unchanged.
- [ ] **Step 2: Grid tests**, in `grid/reflow/tests/saved.rs` with `grid`, `cursor`, `pending`:
  - `a_saved_place_never_moves_text`: for every grid in `cases.rs`'s `CASES` (make it `pub(super)`), widths 1 to 12 and
    a save on every row and column, the rows, history and live cursor equal those of a reflow with `saved: None`.
  - `a_saved_place_equal_to_the_cursor_stays_equal`: same loop, the save at the live cursor.
- [ ] **Step 3: Random test.** `check_reflow` (`terminal/random.rs:159`) passes the primary's save, and
      `check_reflow_against_full_rewrap` also compares the saved place. `Step::Resize` asserts, for each screen, that a
      save equal to the live place before the resize equals it after.
- [ ] **Step 4:** Run `cargo test -p jetty-vt`. First add the signatures with today's placement, so it compiles and the
      behaviour tests fail. Expected to fail: table rows 1 to 4, 6, 11 and 12, and the renamed `save.rs` test. The
      other rows already hold today and guard the new code; Step 6 shows each failing.
- [ ] **Step 5:** Implement. `cargo test -p jetty-vt`: all pass; report counts.
- [ ] **Step 6: Breaks**, one at a time, naming the test that fails for each:
  - clamp the row before `resize_rows` (`…combined_resize_brings_back`);
  - use `used_rows(max(cursor.row, saved.row))` (`a_saved_place_never_moves_text`);
  - drop the `row >= used` case (`…keeps_its_distance`);
  - ignore the save's `pending_wrap` (the renamed `save.rs` test).
  - give a save clamped to the first row column 0 (`…went_to_scrollback…` and `…stays_with_the_first_row`);
  - clamp a save below the screen to row 0 (`…the_resize_dropped…`);
  - make every place past the new width a pending wrap (`…past_its_lines_text_is_clamped`).
- [ ] **Step 7: Docs and quotes**, in the same commit, or the gate fails in `tests/sources.rs`.
  - Inventory, "Resize: columns" notes cell: "The cursor and the primary screen's saved cursor reflow with their text. A
    saved cursor whose text left the screen goes to the first row (text in scrollback) or the last (text dropped below).
    The alternate screen's saved cursor keeps its row, and its column is cut to the new width."
  - `04-resize.toml`: replace the old quote with the new text in every entry. Check with
    `grep -c 'The saved cursor keeps its row, shifted' tools/vt-diff/corpus/04-resize.toml`: 14 before, 0 after.
  - `storage.md`: in **Resize**, replace the sentence "A column change does not reflow the saved cursor: … stays
    pending." with the placement rules from the decision table, including "a saved cursor never changes where text
    goes" and the later-resize limit. In **Reflow**, name the save as the second place relocated. In **`GridCursor`**,
    name `SavedPlace`.
  - `architecture.md` (the `Cursor` bullet) and `Cursor`'s and `resize`'s rustdoc: drop the two deleted methods.
- [ ] **Step 8:** `cargo test -p vt-diff`, then `scripts/check.sh`. Commit
      `fix(jetty-vt): the primary's saved cursor reflows with its text` (`Refs #666`).

## Task 2: An upgrade carries the primary's place under the alternate screen (jetty-vt, #666)

**Files:**
- Modify: `crates/jetty-vt/src/state_vt/mod.rs` (`write_alternate`), `state_vt/screen.rs` (`write_cup` to `pub(super)`),
  `state_vt/observe.rs`, `state_vt/observe/asserts.rs`, `state_vt/tests/alternate.rs`,
  `docs/engineering/jetty-vt/state-writer.md`

**Interfaces:** `Observed` gains `primary_place: Option<(u16, u16)>`: the primary cursor's row and column when the
alternate is active, else `None`. `Walk::observed` compares it.

- [ ] **Step 1: Tests**, in `alternate.rs`:
  - `a_resize_after_a_round_trip_under_the_alternate_lays_out_the_primary_the_same`: a 10×6 terminal fed
    `aaaaaaaaaa\r\nbbbbbbbb\r\nprompt\x1b[?1049h`; a second one fed its `state_as_vt()`. Resize both to 4×6 and feed both
    `\x1b[?1049l`. Both: rows `aaaa,aa,bbbb,bbbb,prom,pt`, history `aaaa`, cursor (5, 2). Then
    `assert_observe_the_same`.
  - Adversarial, through `assert_round_trips`: the primary left with a pending wrap; inside margins with origin mode on;
    entered by `?47h` and by `?1049h`; with and without a primary save.
- [ ] **Step 2:** Add the projection field. Run `cargo test -p jetty-vt --lib state_vt terminal::random`. Expected: the
      new test and several existing round trips fail at `primary_place`. This run is the named break (no `CUP`).
- [ ] **Step 3:** In `write_alternate`, when the alternate is active, write `CUP` to the primary cursor's place before
      `?47h`. Margins, origin mode and character sets are still the defaults there, so the row is absolute, and the
      alternate's own cursor is placed later.
- [ ] **Step 4:** Tests pass. `every_pin_restores_as_this_build_reads_its_input` passes with no new pin and no excuse:
      the pinned input ends on the primary, so its bytes do not change. An older server reads the new bytes too (`CUP`).
- [ ] **Step 5:** `state-writer.md`: output order item 3 gains the `CUP` and its reason. The "inactive screen's cursor …
      nothing observes them" item now excepts the primary's row and column, which a resize's reflow is anchored to; its
      pending wrap is still not carried. Fix the matching comments in `mod.rs` and `observe.rs`.
- [ ] **Step 6:** `cargo test -p jetty-term -p jetty-pty`, then `scripts/check.sh`. Commit
      `fix(jetty-vt): a handed-over screen keeps the primary's place under the alternate` (`Refs #666`).

## Task 3: The corpus records the ruling; the references' failures are listed (#666)

**Files:** `tools/vt-diff/corpus/04-resize.toml`, `tools/vt-reference/known-failures.toml`.

- [ ] **Step 1:** Add these cases after `saved_pending_wrap_follows_a_widening_resize`. All have `principle = 3` and
      `covers = ["Resize: columns", "DECSC contents"]`, plus `` "`DECSET 1049`" `` on the first and `"Resize: rows"` on
      the fourth.

  | Case | size | steps | expect |
  |---|---|---|---|
  | `saved_cursor_follows_its_text_through_a_narrowing` | [10, 4] | `abcdefgh\r\nprompt\e[?1049h`, resize [5, 4], `\e[?1049lX` | screen `abcde,fgh,promp,tX`; cursor [3, 2] |
  | `saved_cursor_follows_its_text_through_a_widening` | [5, 4] | `abcdefgh\r\nprompt\e7`, resize [10, 4], `\e8X` | `abcdefgh,promptX,"",""`; [1, 7] |
  | `saved_cursor_whose_text_is_in_scrollback_goes_to_the_first_row` | [10, 3] | `abc\e7defgh\r\nijklmnop\r\nqrstuvwx`, resize [4, 3], `\e8X` | `mnoX,qrst,uvwx`; scrollback `abcd,efgh,ijkl`; [0, 3] |
  | `saved_cursor_follows_its_text_when_columns_and_rows_change` | [10, 3] | `abcdefgh\r\nij\e7klmnop\r\nqrstuvwx`, resize [4, 5], `\e8X` | `efgh,ijXl,mnop,qrst,uvwx`; scrollback `abcd`; [1, 3] |
  | `saved_cursor_below_the_text_keeps_its_distance` | [10, 4] | `abcdefgh\e[3;3H\e7\e[H`, resize [5, 4], `\e8X` | `abcde,fgh,"","  X"`; [3, 3] |
  | `saved_pending_wrap_follows_a_narrowing_resize` | [5, 3] | `abcde\e7`, resize [3, 3], `\e8X` | `abc,deX,""`; [1, 2] |

  Sources, one quote per entry: the #666 ruling (quoted in **Spec**; cite the issue URL as the #228 entry does),
  `principles.md` principle 3, the new inventory sentence, and for the first two the kitty `screen_resize()` quote
  already in this file. The fifth cites the `storage.md § Storage`, Resize sentence Task 1 wrote.
- [ ] **Step 2:** `cargo test -p vt-diff`: passes on jetty-vt. Break: restore `follow_column_resize`'s row-keeping in
      `resize_screen`, and watch `conformance.rs` name the new cases.
- [ ] **Step 3:** Run `cargo run --release --locked --manifest-path tools/vt-reference/Cargo.toml -- conformance` and
      read each new case's mismatches. In the prototype rio and alacritty both failed every new case but the
      scrollback one. Add one entry per engine and failing case, in the file's order, each `reason` from what that run
      prints. The cause to confirm: both only clamp the saved column on a column change (rio
      `crosswords/grid/resize.rs:335,562`, alacritty `grid/resize.rs:387`), and where the layout differs too, say so.
      No existing entry should change; if one does, record a ruling.
- [ ] **Step 4:** `scripts/check-vt-reference.sh` and `scripts/check.sh`. Commit
      `test(vt-diff): the corpus holds a saved cursor's reflow` (both files, `Refs #666`).

## Task 4: The reference gap class (vt-reference, #625)

**Files:**
- Create: `tools/vt-reference/src/differential/gap.rs` (its tests in `differential/gap/tests.rs`)
- Modify: `tools/vt-reference/src/differential.rs`, `differential/fuzz.rs`, `differential/tests.rs`, `src/main.rs`
  (header docs), `docs/adr/0059-reference-engines-outside-the-workspace.md`

**Interfaces:**
- `Class::ReferenceGap`, declared between `ReferencesDiffer` and `Intended` (the declaration order is the report order).
- `gap.rs`: `const GAP_MODES: [u16; 3] = [47, 1047, 1048]`;
  `fn neutralized(case: &Case) -> Option<Case>`: the case with each gap mode's digits replaced by as many `9`s, or
  `None` when it uses none. `?99`, `?999` and `?9999` are modes no engine knows, so lengths, step boundaries and parser
  effects stay the same.
  `fn settle(lead: CaseReport, replay: CaseReport) -> CaseReport`: the rule below, pure.
- `compare` applies it only when `classify` says `Lead`, jetty-vt did not panic, and `neutralized` is `Some`.

**The rule.** The replay's class decides:

| Replay | Report |
|---|---|
| `Agree` or `Intended` | `ReferenceGap` with the original lines |
| `Lead` | `Lead` with the **replay's** lines (the difference the modes do not explain), then the note "also uses modes the references ignore; differs without them" |
| `ReferencesDiffer` | the original `Lead`: the replay proves nothing |

The note is the last line and survives the `LINES_PER_CASE` cut, so `kind_of` still reads the difference. "References
differ" cases are never replayed: the mode cannot cause a split between two engines that ignore it.

**What counts as using a mode:** `ESC [ ?`, then only digits and `;`, then `h` or `l`, with a parameter equal to a gap
mode. The scan runs over the bytes of all steps as one stream (a resize does not end a sequence). Anything stranger (a
control character inside the sequence, a sub-parameter) is not recognized, so it stays a lead: the error is always on
the loud side.

- [ ] **Step 1: Tests** in `gap/tests.rs`:
  - `neutralized_replaces_only_gap_modes_in_dec_set_and_reset`: `\x1b[?47h`→`\x1b[?99h`; `\x1b[?1049;47;7l`→
    `\x1b[?1049;99;7l`; `\x1b[?1047;1048h`→`\x1b[?9999;9999h`; `\x1b[?047h`→`\x1b[?999h`; steps `\x1b[?4`, a resize,
    `7h` → `\x1b[?9`, the resize, `9h`. `None` for: `\x1b[47h`, `\x1b[?147h`, `\x1b[?1049h`, `\x1b[?47$p`,
    `\x1b[?47:1h`, `\x1b[?47` at the end, plain `47h`.
  - `settle` by table: every row above, and the note present on a lead whose replay has `LINES_PER_CASE` lines.
  - `the_references_ignore_every_gap_mode`: for each mode `n` and each engine in `EngineKind::REFERENCES`, on 15×4,
    `ab\x1b[2;2H\x1b[?{n}hcd\x1b[?{n}lef` observes the same as its neutralized form. jetty-vt's two differ (so the stream
    tells the mode), and all three agree on the neutralized form.
  - On real engines, 15×4: `\x1b[?1049h\x1b[?47l\x1b[S` is `ReferenceGap`.
    `a_real_difference_beside_a_gap_mode_is_still_a_lead`: `\x1b[?47h\x1b[?47l\x1b[1m\x1b#8o` is `Lead`, first line
    `attrs:`, last line the note.
  - `a_jetty_vt_panic_in_a_stream_with_a_gap_mode_is_a_lead`: synthetic observations. Factor the guard into a function
    that takes them.
  - In `differential/tests.rs`: `a_history_surplus_with_no_resize_on_real_engines_is_not_intended` now asserts
    `ReferenceGap`; update the two exact-summary tests and `the_fuzz_report_labels_and_counts_every_class`.
- [ ] **Step 2:** See them fail, then implement.
  - `render` section heading: "jetty-vt differs only by a mode the references ignore (reference gap):".
  - Both summary lines gain `reference gaps: N` between "references differ" and "intended".
  - Fuzz labels: `("GAP", "reference gap")`.
  - The module doc and `main.rs`'s header describe five classes.
  - `corpus::random` does not change.
- [ ] **Step 3: Breaks:** classify every use as a gap (the real-difference test fails); skip the panic guard (the panic
      test fails); scan each step alone (the split-sequence row fails).
- [ ] **Step 4:** Run `fuzz 1 2000` and compare with Task 0's counts: "references differ" unchanged, leads down by
      exactly the reference gaps (prototype: 50). Record both lines in the ledger. If the gap count is not above zero,
      stop: the replay is not running.
- [ ] **Step 5:** Revise ADR-0059 in place: the status line, and Decision item 4: "**A reference gap is its own class.**
      rio-vt and alacritty implement only `?1049` and ignore `?47`, `?1047` and `?1048`. A stream where they agree and
      jetty-vt differs is replayed with those modes replaced by one no engine knows. If the difference goes, it is a
      reference gap, listed in its own section and count; if one remains, it is a lead. A panic is always a lead. The
      generator keeps emitting the modes. Bound: a fault in jetty-vt's own handling of these modes also reads as a gap;
      the corpus is what checks it." Add to "What we now must do": on a reference version bump,
      `the_references_ignore_every_gap_mode` says whether the list still holds. `## Revisions` entry: the date, #625,
      "Added, replacing no text: Decision 4 and its Consequences line", and why.
- [ ] **Step 6:** `scripts/check-vt-reference.sh` and `scripts/check.sh`. Commits:
      `feat(vt-reference): a difference only an unimplemented mode explains is a reference gap` and
      `docs(adr): ADR-0059 gives reference gaps their own class` (`Refs #625`).

## Task 5: Close the plan

- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files
      changed here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what
      needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what
      is larger. File each deferred item as an issue and recommend it. #358 (the other leads) and #314 (line ids on live
      rows) are larger: leave them.
- [ ] **Rebase** onto `main`. `git log --oneline <old-base>..main -- crates/jetty-vt tools docs/engineering docs/adr`:
      re-read anything that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh` and `scripts/check-vt-reference.sh`, with counts.
- [ ] Write "## Ledger of rulings" into this file and commit it (`docs(plans): the vt-rulings plan's ledger`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:**
  - `gh issue close 666 --comment "Landed in <sha>: the primary's saved cursor reflows with its text, also after an upgrade."`
  - `gh issue close 625 --comment "Landed in <sha>: …"`, stating the rule for a stream that also differs without the mode.
  - Comment on #358: new lead and gap counts for `fuzz 1 1000`.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: check each decision has its home (`storage.md`,
      `state-writer.md`, the inventory, the corpus, ADR-0059), `git grep -n 2026-12-15-vt-rulings`, delete the file,
      name the sha of its last version in the commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/vt-rulings` branch. Report the ledger, the counts and the issues
      filed. A real window resized with vim open is NOT MEASURED here; offer it to the owner as a hand check.

## Ledger of rulings

Executed 2026-12-15 from b34b8afd. Each line: the decision, why, and the cost if it is wrong.

1. **#668 fixed on this branch.** Review of Task 1 found that a resize that narrows the columns and adds rows dropped
   text the taller screen has room for, so a save on that text ended on a blank row. The reflow now has room for the
   larger of the old and new row counts. Cost: revert one commit and reword one sentence in three places.
2. **The reflowed screen's top counts from the larger row count, not the old one.** With no scrollback, or a small
   cap, the old count still lost text above the cursor. A probe of 1.5 million cases found no other screen that
   changed. Cost: a different top row after a narrower, taller resize.
3. **A test grid with blank rows below its text** joined `CASES`: without it, the break "count the save's row as used"
   passed. Cost: one more test grid.
4. **Two of Task 3's corpus cases moved their `ESC 7`** (scrollback; columns and rows): as planned, the old row equalled
   the right one, so they passed with the saved row merely kept. Cost: none, the rules are the same.
5. **One corpus case added for #668.** Cost: one case.
6. **Task 4's baseline was taken at its own base, not Task 0's:** Task 1 moves the lead count (1,483 at b34b8afd, 1,484
   after Task 3). Cost: none, both are recorded.
7. **ADR-0059 says "a panic in jetty-vt is never a reference gap"**, not "a panic is always a lead": a panic in a stream
   where the references differ is sorted as that. Cost: one sentence.
8. **The fuzz generator is unchanged, and the ADR says what it emits:** `?47` and `?1049`, never `?1047` or `?1048`. The
   ruling on #625 assumed it emits all three. #672 proposes adding them; it shifts every seed. Cost: the fuzz does not
   exercise two modes until then.
9. **The primary's pending wrap is still not carried across an upgrade**, as the decision table says. Cost: after an
   upgrade under an alternate-screen program entered from a full last line, a resize can place the primary one row off.
10. **`reflow_cols` stays at 73 lines**, as long as before this plan, with the choice of the screen's top extracted.
    Cost: one more refactor.

**Counts.** `fuzz 1 2000`: leads 1,484 → 1,434, references differ 319 → 319, reference gaps 50. `fuzz 1 1000`: leads
712, references differ 165, reference gaps 27.
