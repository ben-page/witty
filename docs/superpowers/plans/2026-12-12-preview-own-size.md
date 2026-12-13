# Preview at Its Own Size Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A preview in the Overview never resizes the terminal it shows, so the program never redraws or rewraps
because someone looked at it; a terminal update carries row starts only when they changed; and a focused preview
takes input-method text (#472).

**Architecture:**
- **Today (#463).** A preview that is not focused already draws the terminal at its own size, cropped to the box
  (`PreviewGrid` in `crates/jetty-ui/src/overview/preview_state.rs`: the columns from the left, the rows
  `visible_rows` picks to keep the cursor in view). When the keyboard moves into the preview (`Focus::Preview`),
  `sync_preview_hold` (`crates/jetty-ui/src/app/preview_hold.rs`) sends `ClientMsg::Resize` with the box's size; the
  server makes that window the size holder (`crates/jetty-server/src/router/preview_hold.rs`), and leaving the preview
  sends `ReleasePreviewSize`, after which the owning window is told `SizeReleased` and sends its own size again. Each
  focus and each release is a resize: the program gets SIGWINCH and redraws in its own window, the whole history
  reflows under the terminal lock (#394: 17 ms per 10,000 rows of lines that rewrap), and output that arrives meanwhile
  wraps at the preview's width. ADR-0021 first said a preview never resizes; protocol 17 amended it so typed text wraps
  inside the box.
- **After.** A preview never sends `Resize`, and the server never applies a resize from a window that does not own
  the terminal. The hold, `ReleasePreviewSize` and `SizeReleased` are deleted. A focused preview crops as an unfocused
  one does, and also follows the cursor's column, so typed text stays visible. A terminal that no window shows is
  previewed the same way.
- **Row starts (#468).** `TermUpdate::row_starts` becomes `Option<Vec<Pos>>`: `Some` on every full update and
  whenever the starts differ from the last ones this session sent for the terminal, `None` otherwise. The client keeps
  the last set it received.
- **Input methods (#472).** With the keys in the preview, the window's input method serves the previewed terminal:
  the preedit is drawn into the screen the preview paints and shows through the crop at the cursor, and a commit goes
  to that terminal as text. It comes after Task 2 because the caret's place depends on the crop and the column
  follow.
- **One wire change:** `PROTO_VERSION` 25 → 26 for both issues (`crates/jetty-protocol/src/lib.rs`), with the golden
  bytes moved in the task that changes them.
- **Not changed:** jetty-render. Streaming a preview (`streamed_set`, `preview_only`, the damage map). A window's own
  pane sizes. The Overview's layout.

**Tech Stack:** Rust 1.100, edition 2024; egui 0.38; postcard. No new dependency.

**Spec:** issues #463, #468 and #472 (`gh issue view <n> --comments`); the issue wins where this plan is silent, except
where the decisions below correct #463's description (it says opening a preview resizes; only focusing one does).
Context: #250, #131, #394, #251 item 3. **Binding:** `docs/engineering/standards.md` §2 (wire types exhaustive, no
dead arms) and §3; ADR-0012 (wire evolution: one bump, pins move in the same commit); ADR-0021 (amended by Task 1); ADR-0025 (amended by Task 4);
ADR-0006 (vocabulary).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| **Whether a focused preview resizes** (reverses ADR-0021's protocol-17 amendment) | It does, so typed text wraps inside the box. | **Never.** A look must not change what the program sees: today a Tab into the preview makes vim or a coding agent's interface redraw in its real window, reflows the history under the lock, and moves content on a key press. Deleting the hold removes about 630 lines (two wire messages, a server module, a UI module and their tests). Cost: a terminal wider than the box shows a crop while you type in it (the box is often 40% to 70% of the window's width); open the terminal in its window to see all of it. | Keep the resize: every focus and release is a SIGWINCH and a reflow (#394), and output arriving meanwhile wraps at the preview's width for good. |
| Crop or scale | Crop (unfocused). | **Crop.** Scaling needs no renderer change (the GPU viewport follows the paint rect), but a full-width terminal in a same-size window scales to about 0.37 to 0.5, and the atlas has one mip level with linear filtering: text is not legible there, and 1-pixel lines drop out. A crisp smaller font needs a second atlas. | Scale: illegible in the common case. Scale to a floor, then crop: a taste call for later, once crop is in use. |
| Which columns a focused preview shows | The columns from the left; typing past the right edge is invisible. | **Follow the cursor's column while the preview has the keys** (`visible_cols`, the counterpart of `visible_rows`): the view moves only when the cursor crosses an edge. An unfocused preview stays anchored left, so nothing moves while you only look. | Always left-anchored: typed text past the edge cannot be seen. |
| A previewed terminal no window shows | A focused preview resizes it, and it keeps that size after. | **The same rule as any preview:** drawn at its own size (the last size a window gave it, or 80×24), never resized. One rule, no server state. | Let a preview resize it while no window holds it: two rules, and the reflow cost stays for those terminals. |
| The two removed messages | — | **Removed, not reserved** (standards §2: exhaustive wire types, no dead arms). Later variants renumber; their pins move in Task 1. | Keep them as reserved variants: dead arms in every match. |
| Row starts' shape (#468) | Every update carries one per viewport row. | **`Option<Vec<Pos>>`: `Some` on every full update and when they changed since this session's last update of the terminal; `None` means unchanged.** The type change makes every reader a compile error, so none is missed. A full update always carries them, so every resync path (a new view, a preview, a dropped frame) is safe for starts as it is for cells. | An empty `Vec` for "unchanged": same bytes, but a reader that checks `first()` misreads it silently. Starts only for the rows sent: a client merge, and a scroll still needs all of them. |
| How #468 is accepted | — | **By bytes, asserted in a test** (a one-row update of a 200×50 terminal whose starts did not change is 198 bytes smaller than today: 199 bytes of starts become a one-byte `None`), plus `frame/*` and `update/*` reading "slower" on no case (`scripts/bench-ab.sh`). | A time verdict: the framing gain is about 10% of a 2 µs frame, at the edge of what the A/B separates. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh preview-own-size`. Never commit on `main`. TDD: every new
  check is shown failing once before it is trusted. The gate is `scripts/check.sh`; report counts
  ("Passed: N, Failed: 0").
- One `PROTO_VERSION` bump, 25 → 26, made in Task 1; Task 3 adds its change to the same version's line in
  `lib.rs`'s list. Golden bytes (`crates/jetty-protocol/tests/golden.rs`) and the sample pin tables
  (`crates/jetty-protocol/tests/samples/mod.rs`) move in the task that changes them, never later. `SUPPORTED_PROTOS`
  stays one entry (v1 is a private release candidate: no compatibility machinery).
- Check before starting whether `plan/upgrade-handoff` has landed: it edits `crates/jetty-protocol/src/handshake.rs`,
  which lists `ServerMsg::SizeReleased`. Rebase onto it if it has; if it lands during this plan, the second to land
  rebases.
- Conventional Commits scoped by crate; a commit that spans crates names them (`feat(jetty-server,jetty-ui): …`).
  Stage by path. `Fixes #463` on Task 2's last commit, `Fixes #468` on Task 3's, `Fixes #472` on Task 4's.
- UI rules: nothing moves on a key press except where the decisions table says (the column follow); no per-frame
  allocation in the preview's sync (it already rewrites only rows that changed).
- Keep a ledger of rulings (deviation, reason, cost if wrong); at the end write it into this file as
  "## Ledger of rulings" and report it.
- Standards: no `unwrap`/`expect` outside tests except documented invariants; nothing blocks the router or the
  render loop; ADR-0006 vocabulary.
- The closing task (Task 5): rebase onto `main`, `scripts/check.sh` green with counts, then the session lands itself
  with `scripts/land.sh`, closes #463, #468 and #472 with the landed sha, comments on #250, #131 and #394, and removes its
  worktree and branch.

## Review Focus

1. **Typing into a focused preview of a terminal wider than the box.** The cursor stays visible as text runs past the
   right edge, and moving the cursor back left (Home, a backspace run) brings the left columns back. *Task 2's
   `visible_cols` tests and a frame test.*
2. **A preview whose terminal is resized by its own window meanwhile.** The window's resize goes through; the preview
   re-crops at the new size with no stale columns. *Task 2.*
3. **A window that still has a pane of the previewed terminal.** Its pane pass keeps sending its own size; nothing in
   the preview path skips it any more (`holds_size` is gone). *Task 1.*
4. **An update without row starts arriving at a client that has none yet** (a new view, a reconnect). The server
   never sends `None` before a full update to that session; the client treats a short or missing set as unknown, as
   `pos_at` already does. *Task 3.*
5. **A frame split in two** (`write_update`'s oversize path): both halves agree on `row_starts` (`Some` with the same
   set, or `None`). *Task 3.*
6. **A composition in the preview when the preview's terminal changes** (another row selected, the keys leaving the
   preview, the Overview closing, the preview switching between the window's own screen and a streamed one). The
   preedit leaves the old screen, the composition is interrupted, and a late commit reaches no terminal. *Task 4.*

---

### Task 1: A preview never resizes; the hold and its two messages are gone

One compile unit: removing the two wire variants breaks every exhaustive match in `jetty-protocol`, `jetty-server`,
`jetty-ui` and `jetty-tray` at once.

**Files:**
- Modify: `crates/jetty-protocol/src/messages/client.rs` (`ReleasePreviewSize`), `messages/server.rs`
  (`SizeReleased`), `caps/client.rs`, `caps/server.rs`, `handshake.rs`, `lib.rs` (`PROTO_VERSION = 26` and its
  list line), `tests/golden.rs`, `tests/samples/mod.rs`.
- Modify: `crates/jetty-server/src/router/preview_hold.rs` (delete all but `forget_previews`; move that to
  `router/observers.rs` and delete the file if nothing else is left), `router.rs` (the `preview_holds` field, its
  init, the call on leave), `router/commands.rs` (`resize` applies only to a terminal `w` owns; the
  `ReleasePreviewSize` arm; the `Reach::Shown` and `terminal_command` docs), `router/observers.rs` (`set_preview`'s
  end-hold lines, the observer lists), `client.rs`, `router/overview_actions.rs`, `router/panics.rs` (match lists),
  `tests/common/mod.rs` (`size_released`), `tests/overview.rs`, `src/router/terminals/tests.rs`.
- Modify: `crates/jetty-ui/src/app/preview_hold.rs` and `preview_hold_tests.rs` (delete), `app.rs`, `app/view.rs`
  (the pane pass no longer asks `holds_size`), `app/overview.rs`, `app/session.rs`, `app/test_support.rs`,
  `app/session_tests.rs`, `conn/threads.rs`.
- Modify: `crates/jetty-tray/src/service.rs` (its match arm).
- Modify: `docs/adr/0021-overview-tray-and-notifications.md` (the protocol-17 amendment: a preview never resizes
  again, protocol 26; state the cropped-text trade-off), and the user docs if they describe the preview's resize
  (`git grep -n -i 'preview' docs/user`).

**Interfaces:**
- Produces: no `ClientMsg::ReleasePreviewSize`, no `ServerMsg::SizeReleased`; `Router::resize(w, t, cols, rows)`
  ignores a terminal `w` does not own (as `a_resize_of_a_terminal_not_previewed_is_still_dropped` already pins for
  one it neither owns nor previews). `PROTO_VERSION == 26`.

- [ ] **Step 1: Write the failing tests.**
  - Server, `tests/overview.rs`: replace `a_preview_resize_reaches_the_terminal` with
    `a_preview_resize_of_a_shown_terminal_is_dropped` (the state it builds: window `a` previews window `b`'s terminal;
    `a` sends `Resize`; after a `sync`, `b`'s terminal keeps `b`'s size: assert `(cols, rows)` as
    `a_resize_of_a_terminal_not_previewed_is_still_dropped` does). Replace
    `a_detached_terminal_resizes_and_releases_quietly` with
    `a_preview_resize_of_a_terminal_no_window_shows_is_dropped` (`detached_workspace`; the size stays the last
    window's). Delete the nine release tests that pin the hold (`releasing_tells_the_owner` …
    `an_empty_window_preview_resizes_releases_and_leaves`; the list is in the file between the `release` helper and
    `a_resize_of_a_terminal_not_previewed_is_still_dropped`); keep that last test unchanged.
  - Server unit, `router/terminals/tests.rs`: `an_exit_clears_a_stopped_previewed_terminal_with_a_rerun_and_a_held_press`
    loses its preview resize and its `size_releases` assertion; `references()` loses its hold slot.
  - UI: `focusing_the_preview_sends_no_resize` (the state `focusing_the_preview_resizes_to_its_fit` in
    `preview_hold_tests.rs` builds; move the setup into `overview_tests.rs` before deleting the file): Tab into the
    preview, run a frame, assert no `ClientMsg::Resize` for the previewed terminal and no `ReleasePreviewSize`.
    `the_pane_pass_sends_its_own_size_while_its_terminal_is_previewed`: the window shows the terminal in a pane and
    in the preview; a pane resize is sent as before.
  - Protocol: `proto_version_is_26`; `golden.rs`'s `preview_size_messages_are_pinned` is deleted; the pins of every
    later variant move (`launch_handoff_is_pinned`, `move_terminal_to_new_window_is_pinned`,
    `raise_workspace_is_pinned`, `held_commands_are_pinned`, `link_messages_are_pinned`, `sync_and_synced_are_pinned`,
    `paste_raw_is_pinned`; the sample pin tables): show one failing before the bytes are updated.
- [ ] **Step 2:** Run `cargo test -p jetty-server --test overview`, the UI and protocol tests: the new ones fail.
- [ ] **Step 3:** Delete and change as listed. `resize` keeps its `guarded` path for owned terminals only.
- [ ] **Step 4:** `cargo test --workspace`; `cargo clippy --workspace --all-targets -- -D warnings`;
  `git grep -n -E 'ReleasePreviewSize|SizeReleased|preview_hold|holds_size' -- crates apps` prints nothing.
- [ ] **Step 5:** Commit `feat(jetty-server,jetty-ui,jetty-protocol): a preview never resizes the terminal it shows`
  (Refs #463), the ADR amendment included.

### Task 2: A focused preview follows the cursor's column

**Files:**
- Modify: `crates/jetty-ui/src/overview/preview_state.rs` (`visible_cols`, `PreviewGrid::sync`),
  `crates/jetty-ui/src/overview/overlay.rs` or `app/overview.rs` (pass whether the preview has the keys).
- Test: `crates/jetty-ui/src/overview/preview_state_tests.rs`, `crates/jetty-ui/src/app/overview_tests.rs`.

**Interfaces:**
- Consumes: `visible_rows(rows, fit, cursor_row)` as the model.
- Produces: `fn visible_cols(cols: u16, fit: u16, cursor_col: Option<u16>, from: u16) -> u16` returning the first
  column shown: `from` when the cursor is within `from..from + fit` (or hidden), else the least shift that brings it
  inside; `0` when everything fits. `PreviewGrid` keeps `from` between frames and resets it to `0` when the
  terminal, its size or the focus changes. `PreviewGrid::sync` gains `focused: bool`; unfocused uses `0`.

- [ ] **Step 1: Write the failing tests:**
  - `visible_cols_keeps_the_cursor_column`: `(cols 200, fit 80, cursor 79, from 0) → 0`;
    `(cursor 80, from 0) → 1`; `(cursor 150, from 0) → 71`; `(cursor 10, from 71) → 10`; `(cols 60, fit 80, any) → 0`;
    `(cursor None, from 40) → 40`.
  - `an_unfocused_preview_stays_anchored_left`: `sync` with `focused: false` and the cursor at column 150 copies
    columns `0..80`.
  - `a_focused_preview_shows_the_cursor_column`: as above with `focused: true`: columns `71..151`, cursor drawn at
    column 79 of the box.
  - `a_preview_recrops_when_its_terminal_is_resized`: from `71`, the source shrinks to 100 columns with the cursor
    at 20: `from` resets, no stale cells (Review Focus 2).
  - Frame test in `overview_tests.rs` (`previewing_nine`, `painted_and_prepared`): typing into a focused preview of
    a wide terminal past the edge keeps the cursor cell inside the painted callback rect.
- [ ] **Step 2:** They fail (`visible_cols` does not exist; `sync` is left-anchored).
- [ ] **Step 3:** Implement. Only the rows whose copied cells differ are rewritten, as today; a column shift
  rewrites every row once.
- [ ] **Step 4:** `cargo test -p jetty-ui`; fmt; clippy.
- [ ] **Step 5:** Commit `feat(jetty-ui): a focused preview follows the cursor's column` (Fixes #463).

### Task 3: Row starts only when they changed

**Files:**
- Modify: `crates/jetty-protocol/src/messages/term.rs` (`TermUpdate::row_starts: Option<Vec<Pos>>` and its doc),
  `caps/server.rs` (`Some(v)` ⇒ `v.len() == rows`; `None` passes), `caps/tests.rs`, `lib.rs` (version 26's line),
  `tests/golden.rs` (the two `TermUpdate` pins), `tests/samples/mod.rs`, `tests/external_construction.rs`.
- Modify: `crates/jetty-server/src/session.rs` (`Visible` keeps the last starts written; `snapshot` compares after
  the lock is dropped; `write_update`'s split halves), `crates/jetty-server/tests/common/mod.rs` (the test client
  keeps the last set), the server tests that read `u.row_starts` (`tests/input.rs`, `tests/security.rs`,
  `tests/isolation.rs`, `tests/queries.rs`: `git grep -n row_starts -- crates/jetty-server/tests`).
- Modify: `crates/jetty-ui/src/term_view.rs` (`apply` keeps the stored set on `None`; `selection_survives` and
  `range_survives` read `u.row_starts.as_deref().unwrap_or(&self.row_starts)`), test constructors in jetty-ui.
- Modify: `crates/jetty-term/benches/pipeline.rs` (`frame/one_row_200x50` sends what the session now sends for an
  unchanged set; ids unchanged).

**Interfaces:**
- Produces: `TermUpdate::row_starts: Option<Vec<Pos>>`. Server rule: `Some` when `full`, or when the starts differ
  from the last `Some` this session wrote for the terminal; otherwise `None`. Client rule: `None` keeps the last set.

- [ ] **Step 1: Write the failing tests:**
  - Protocol: `row_starts_must_match_rows_when_present` (`Some` with `rows - 1` entries is refused; `None` passes);
    `unchanged_row_starts_cost_one_byte` (a one-row 200×50 update built as `frame/one_row_200x50` builds it,
    encoded with `Some(50 starts)` and with `None`: `None` encodes the field in one byte, and the two frames differ by
    the starts' encoded length, 199 bytes at that size; measure once, then pin both numbers).
  - Server, `session.rs` unit tests (the state `only_the_primary_takes_the_damage` builds):
    `unchanged_row_starts_are_not_sent` (two pushes with one in-place row edit between: the second carries `None`),
    `a_scroll_sends_row_starts` (a newline at the bottom between pushes: `Some`), `a_full_update_always_carries_row_starts`
    (a new view, a non-primary session, a dropped frame's resync), `both_halves_of_a_split_update_agree_on_row_starts`.
  - UI, `term_view/tests.rs`: `an_update_without_row_starts_keeps_the_last`,
    `a_selection_survives_an_update_without_row_starts`.
- [ ] **Step 2:** They fail.
- [ ] **Step 3:** Implement; then update the golden `TermUpdate` pins and the samples, showing a pin failing first.
- [ ] **Step 4:** `cargo test --workspace`; clippy. Then the A/B: commit first, then
  `BENCH=jetty-term/pipeline CASES="frame/one_row_200x50 frame/one_row_200x50_without_row_starts frame/full_200x50 update/one_row_200x50 update/full_200x50" ROUNDS=5 scripts/bench-ab.sh HEAD~1`
  beside its A/A `… scripts/bench-ab.sh HEAD`, and the lean drain `scripts/bench-ab.sh HEAD~1` beside its A/A. No case
  may read "slower"; a noisy A/A after one retry makes the time verdict NOT MEASURED (the byte test still accepts
  the change). Record both runs' lines and the loads in the commit body (amend it).
- [ ] **Step 5:** Commit `perf(jetty-protocol,jetty-server,jetty-ui): row starts only when they changed`
  (Fixes #468).

### Task 4: A focused preview takes input-method text

Today the input method is off with the keys in the preview (ADR-0025's availability rule; #161 opened it for the
search bar and the Overview's search box only), so composed text (CJK) cannot be typed into a terminal through the
preview. `app/ime.rs` already routes by target (`ImeTarget`, `target_of`), ends a composition when the target
changes (`ImeUi::moved`, `boundary`), and consumes keys during a preedit; `overview_keys` already gives each unit to
`ime_event` before the overlay.

**Files:**
- Modify: `crates/jetty-ui/src/app/ime.rs` (a preview target; `target_of`; commit, redraw and remove for it; the
  caret rect), `crates/jetty-ui/src/app/overview.rs` (the screen the preview paints, moving the overlay when it
  changes), `crates/jetty-ui/src/overview/preview_state.rs` (the streamed screen to draw into; the crop's offsets for
  the caret), `docs/adr/0025-kitty-switch-and-input-methods.md` (the availability rule), `docs/user/keyboard.md` (the
  Input methods section).
- Test: `crates/jetty-ui/src/app/ime_preview_tests.rs` (new; register it in `app.rs` beside `ime_field_tests`),
  `crates/jetty-ui/src/app/ime.rs`'s unit tests.

**Interfaces:**
- Consumes: `OverviewState::typing_target()` (the previewed terminal while the preview has the keys); Task 2's crop
  (`visible_rows`, `visible_cols` and the `from` `PreviewGrid` keeps); `ClientApp::own_screen`.
- Produces: `ImeTarget::Preview(TerminalId)`, purpose `IMEPurpose::Terminal`; `target_of` takes the typing target
  and maps `InputOwner::Overview` to it when the preview has the keys. Decisions:
  - The preedit is drawn with `TermView::set_preedit` into the screen the preview paints: the window's own view of
    the terminal when this window shows it (the pane under the Overview shows it too, at the same cursor), else the
    preview's streamed screen. `PreviewGrid::sync` copies it with the cells, so the crop and the column follow keep it
    in view. When that screen changes (streamed to own or back: `overview_workspace_changed`, `screen_changed`), the
    overlay leaves the old one and is drawn into the new.
  - A commit is `ClientMsg::Text` to the previewed terminal, the path `type_into_preview`'s text takes; never
    `send_text`, which aims at the window's keyboard terminal.
  - The caret rect is the preview's grid rect and the cursor cell less the crop's first row and column.

- [ ] **Step 1: Write the failing tests:**
  - `ime.rs` unit: `target_of` with the Overview owning the keys and a typing target gives `Preview(t)`; without
    one, as today.
  - `a_commit_in_a_focused_preview_goes_to_its_terminal_as_text`: a terminal of another window, streamed; `Text` to
    it, nothing to the window's keyboard terminal.
  - `a_preedit_shows_in_the_preview_at_the_cursor`: the painted grid's cursor row holds the preedit at the cursor,
    for the window's own screen and for a streamed one.
  - `a_preedit_past_the_box_edge_keeps_the_caret_in_the_preview`: a terminal wider than the box, the cursor near
    the edge: the IME output's caret is inside the painted callback rect (Task 2's follow).
  - `selecting_another_row_ends_the_previews_composition`: the next frame's output interrupts, and a late commit
    reaches neither terminal (Review Focus 6). The same for the keys leaving the preview and the Overview closing.
  - `keys_during_a_preedit_do_not_reach_the_previewed_terminal`.
  - Update `ime_tests::the_input_method_runs_only_when_a_terminal_or_a_field_owns_the_keys` and
    `ime_field_tests::the_overview_runs_the_input_method_only_in_its_search_box` if their cases now differ.
- [ ] **Step 2:** They fail (the input method is off in the preview).
- [ ] **Step 3:** Implement; amend ADR-0025 (the preview takes input-method text) and the user docs.
- [ ] **Step 4:** `cargo test -p jetty-ui`; fmt; clippy.
- [ ] **Step 5:** Commit `feat(jetty-ui): a focused preview takes input-method text` (Fixes #472).

### Task 5: Closing

- [ ] Rebase onto `main` (look for plans that touched `jetty-protocol`, `router/commands.rs`, `app/overview.rs`);
  rebuild; `scripts/check.sh` with counts.
- [ ] Write "## Ledger of rulings" into this file; commit `docs(plans): the preview-at-its-own-size plan's ledger of
  rulings`.
- [ ] `scripts/land.sh`; close #463, #468 and #472 with `landed in <sha>`; comment on #250 and #131 (a preview no longer
  resizes) and on #394 (previews no longer cause reflows; window resizes still do); remove the worktree and branch;
  report the ledger.

## Ledger of rulings

Each entry: the deviation or decision, why, and what it costs if wrong.

1. **Protocol 26 is shared with `plan/upgrade-handoff`.** That branch, unlanded while this plan ran, also sets
   `PROTO_VERSION` 26. This plan kept 26. Why: it started from `main` and lands first, and the plan says the second
   to land rebases. Cost: `plan/upgrade-handoff` takes 27 with its own list line and re-pins its golden bytes after
   this plan's renumbered variants.
2. **Task 1 also edits `tools/jetty-drainbench`, and its grep covers `crates apps tools tests`.** Why: the drainbench
   matched `SizeReleased` and the plan's file list missed it. Cost: none.
3. **Task 3 edits every `row_starts` reader the compiler names, beyond the plan's list.** These are jetty-term's query,
   tests and benches, the server's query tests, and about fifteen jetty-ui files. Readers of the client's set read
   `TermView`'s. Why: the `Option` type makes each one a compile error. Cost: none.
4. **The server records the starts it sent only for an update it wrote** (`Visible::written`, `out.written > 0`). A
   dropped frame sets `needs_full`, so the next update is full and carries `Some`. Why: Review Focus 4; a record
   advanced by a dropped frame would let the server send `None` to a client holding stale starts. Cost if wrong:
   stale selection and link mapping after a scroll.
5. **The byte test pins the measured numbers.** A one-row 200×50 update with unchanged starts is 1,434 bytes, 199
   fewer than 1,633, and `Some(50 starts)` against `None` differs by 200. The plan said 198 and 199. Why: the plan's
   arithmetic was off by one, and #468's own table (1,633 against 1,434) gives 199. Cost: none; the test pins real
   encodings.
6. **The byte test lives in `crates/jetty-term/tests/wire.rs`, not jetty-protocol.** Why: it needs a `TermState` to
   build the bench's frame. Cost: none.
7. **The time verdict for #468 is weak.** No case read "slower", and `frame/one_row_200x50` read "faster" (B/A
   0.85). But the A/B ran at load about 47, against 28 to 37 for its A/A. Acceptance rests on the byte test, as the
   plan allows. Cost: a small framing regression would go unseen until the performance wave.
8. **The rebase onto `main` (for Task 4's arrival) was resolved by hand in four places:**
   - `router.rs` `forget_connection` keeps `view_pace.forget` and drops the hold.
   - `app.rs` keeps `system_fonts_tests` in the test-module list.
   - `overview_tests.rs` imports both `Focus` and `SEEN_DWELL`.
   - `overview/mod.rs` re-exports both `SEEN_DWELL` and `visible_cols`.

   The gate after it: `scripts/check.sh` exit 0, cargo tests Passed: 5157, Failed: 0. Cost: none found.
9. **A screen switch keeps the composition.** When the preview moves between the window's own screen and a streamed
   one, an input-method composition goes on rather than being interrupted, as Review Focus 6's wording says. Why:
   Task 4's decision ("the overlay leaves the old one and is drawn into the new") is more specific, and the terminal
   did not change. Cost: a user sees the preedit move screens instead of losing it.
10. **The column follow tracks the input method's caret while a preedit is drawn, even when the program hides its
    cursor.** Why: coding-agent interfaces hide the cursor, and without this the preedit was cropped out of a
    preview narrower than the terminal. It stays within the one allowed movement, the column follow. Cost: none
    found.
11. **`ime_preview_screen_changed` was removed after the final review.** Why: two reviewers traced that the per-frame
    `ime_output` check already moves the preedit before any paint, and no test could fail for it. Cost: if the
    per-frame check is ever removed, a stale preedit could show for one frame.
12. **The final review's one fix wave took its Important (the product spec still said a preview resizes) and the cheap
    minors.** It skipped the commit-scope nit (no history rewrite) and the style-only struct refactors. Two cosmetic
    leftovers stay: the long module-doc line in `ime.rs:10` and a repeated #468 in a bench comment. Cost: two untidy
    comment lines.
13. **Some behaviour is NOT MEASURED or left for later:**
    - Nothing was tried with a real fcitx5 or IBus. This is ADR-0025's standing limit.
    - The input method in an empty window's Overview was checked only by reading the code.
    - A preedit started in the preview does not scroll a scrolled-back terminal to live. ADR-0025 records this, and
      it matches keys typed into the preview.
    - A previewed terminal that leaves its window's workspace can get one partial update with no row starts into a
      fresh stream before the session turns non-primary. It shows blank until the next output, the same class as the
      cells' existing exposure.
    - A crop that starts on a wide character's spacer shows half a glyph at the left edge.

    The last three are filed as issues.
