# Server Leftovers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag (one, default taken; it blocks no task):** #81 is closed without the "send it in parts" path. Both faults it
still lists are gone (see below), so a large selection can no longer drop a window or hold a terminal's lock. What is left
is a limit: a selection over 63 MiB is not copied, and a notice says so. Lifting it needs a wire change, and the window
would still join the parts into one string for the clipboard. Task 6 files it as its own issue, recommended for later.

**Goal:** A double-click selects the whole word, however long (#396). The Overview never shows a folder a terminal has left
(#124). Two long selections are proved not to drop a window (#81). The two old lists (#124, #45) and the flaky test (#654)
are settled item by item and closed.

**Architecture:**
- **jetty-vt:** a word's span is read in bounded steps. The engine returns what it needs to go on, as a search does.
- **jetty-term, jetty-server:** a span query takes one step per lock until the word ends. No wire change.
- **jetty-server views:** a view is built from the model alone. Only the router's folder polls and events read `/proc`.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency, no protocol change, no environment variable.

**Spec:** the issues.
- #396: "A double-click on a word longer than 512 rows selects a 512-row slice centred on the click, and the client is not
  told that the word went on … Preferred fix, with no wire change: the server resumes the walk across query steps until the
  word ends, the way a scrollback search already works across steps."
- #81: "two large selections in flight can still push the client's backlog over 64 MiB and drop the window; the selection
  `String` is built while the terminal lock is held."
- #124 and #45: old lists of deferred findings. Sorted below.
- #654: `an_overflowing_window_starts_no_helper` failed once with `eof` under load.

**Binding:** `docs/engineering/standards.md` §1.3, §1.4, §2, §3, §6; the server-threads ADR that router-lock adds.

## Already done (close or trim at landing)

- **#654, whole.** Fixed by a1566146, about four hours after the failing commit (c773aa6c) and for the cause measured in
  #652. The test sent 31 `NewTab`s at once. Each queues a counted `Show` of about 150 bytes, and a starved session thread
  let them pass the test's own 8,192-byte budget, so the server dropped the window during the setup. Both overflow tests
  now wait for each tab's view (`tests/overview.rs`, the doc of `overflow_server`). No retry and no larger limit was added.
  Under load, 0 of 144 runs then held over 1 KB of `Show`s, against 142 of 144 before. Task 0 runs it again.
- **#81, both bullets.** The session writes a selection's answer straight to its socket, and only the query's own few
  hundred bytes ever count against the budget (`write_answer`, `session/queries.rs`; `query_size`, `client.rs`). The text is
  read 512 rows per lock and stops at the limit (`Query::step`, `query.rs`), pinned by `a_query_step_visits_one_chunk`. One
  answer is built at a time, so two selections hold one text. Only the two in flight lack a test: Task 3.
- **#396, the drag.** The window already keeps a late word whole: `Selection::apply_span` and `drag_to`
  (`crates/jetty-ui/src/selection.rs`), pinned by `a_drag_before_the_word_span_arrives_keeps_the_word`. A press forgets the
  pending request (`app/pointer.rs`, `forget_span`), so a late answer after another click changes nothing.

### #124, item by item (checked at 9d1090dc)

| Item | Verdict | Evidence or reason |
|---|---|---|
| Views built outside `publish_overview` | Done | Both paths call `want_fresh_overview` (`router/observers.rs`); `overview_now` has one caller |
| A `/proc`-only folder change marks nothing; the dedup can suppress a correction | **Keep**, Task 4 | Live. `observe_cwds` (`router.rs`) marks no Overview, and views read `/proc` themselves |
| `views_are_coalesced` depends on `SO_SNDBUF` | Drop | `overview_is_coalesced` (`client/tests.rs`) pins the rule with no socket. The socket test fails loudly only where the default buffer exceeds about 800 KB |
| Observer overflow dropped silently | Done | `tell_observers` marks overflow through `send_where` (`connections.rs`) |
| `set_shown` clears and re-sets the primary | Drop | The gap is two lines long. Its worst result is one extra full update, never a wrong picture |
| A notification to an ended session returns true; the clone in `queued_size` | Drop | The session's reader reports the end at once. The clone is at most 2 KB, ten times in ten seconds |
| Linear `workspace_of`; no test for an exited scratch; `reveal` of a shown scratch emits a change | Drop | Never measured as a cost. The first line of `Model::reveal` refuses any ended terminal. The extra view is equal to the last |
| Moves into a detached workspace leave it detached | Done | By design, and workspace-moves says so to the user (`Placed`, or a window opens) |
| Four overlapping fields in the client record | Done | `Visibility::of` derives them in one place (`connections/connection.rs`) |
| Missing tests: tray negatives, promotion with a preview, an observer's input and paste | Done | The `…_from_the_tray_is_ignored` tests and their one gate; `an_empty_window_keeps_its_state_when_it_takes_a_workspace`; `input_to_a_terminal_neither_shown_nor_previewed_is_dropped` |
| A window counts as empty before its first view | Done | It is known at connect (`empty_window.rs`); workspace-moves adds the test |
| The bare `jetty-tray` fallback | Done | Stated on `tray_program` and pinned by `the_tray_program_is_beside_the_server_or_found_on_path` |
| `MarkAllSeen` with a second window; `shown_set` when unsubscribed; the golden pin's place | Drop | The code has no per-window branch to get wrong; `to_vec()` would only trade a call for an unstated rule; style |

### #45, item by item (checked at 9d1090dc)

| Item | Verdict | Evidence or reason |
|---|---|---|
| `sent \|= written > 0` has no test | **Keep**, Task 5 | A push counted though nothing was written waits for an answer that never comes. Enough of them freeze the window |
| The folder precedence is written three times | **Keep**, Task 4 | `terminal_cwd` (`view.rs`), `inherited_cwd` (core), and the router's folder read |
| The retarget test can fail on a split burst | **Keep**, Task 5 | Live: an extra reload gives 2 where the test wants 12 |
| Ignored watch errors are not logged | **Keep** the watch, Task 5 | A refused second watch silently stops live reload through a link. A failed unwatch is harmless, and its doc says so |
| Font crates listed by name in `Cargo.toml` | **Keep**, Task 5, if measured | `zeno` (swash's rasteriser), `vello_cpu`/`vello_common` and `font-types` are not listed |
| The stuck-client probe would pass on an idle timeout | Drop | There is no idle timeout, and `a_window_flooding_queries_without_reading_is_dropped` pins the same drop by its cause |
| `trickling_hello` hardcodes 2 s and 3 s | Done | It reads `handshake_limit()` (`tests/security.rs`) |
| Other `sleep 30` tests leak their child on failure | Drop | Only when already failing, and the child ends by itself within 30 s |
| Does eframe drop `ClientApp` at exit? | Done | Yes, from its source: `run_and_return` is the default, and `save_and_destroy` takes and drops the running app (eframe 0.38, `run.rs`, `wgpu_integration.rs`). `SettingsFile::drop` then writes what waits |
| `guarded` calls `kill()` uncontained | Drop | A panic there is caught by the turn since #427, which leaves the programs to the keeper |
| No folder sync after the settings rename | Done | `sync_dir: true` (`jetty-config/src/io/write.rs`) |
| The restart button with no pidfd | Drop | Linux has had pidfds since 5.3, and a failed restart says why. No button would say nothing |
| A `[font]` edit snaps the zoom back; a panicking writer holds reloads | Done | `hold_pending` holds only the keys being written (`settings_state.rs`). With its thread gone the window lets go of the settings port, logs it once and refuses a later Save (`writer_gone`, `app/settings_dialog/save.rs`) |
| Banner prefix | Done | 5bdc6da8 |

## Facts the tasks rest on (checked at 9d1090dc)

- **One span is one lock hold:** `Terminal::span` reads the 512 rows centred on the click and returns `Span { range,
  stopped }`; `TermState::span` drops `stopped`.
- **A step costs about 0.42 ms** (512 rows of 200 columns; 8.2 ms for 10,000 rows in one go: the table of plan
  2026-12-10-review-19-perf). So the default history takes about 20 steps, and the largest allowed (1,000,000 rows) about
  2,000 steps, near 0.8 s, with the window's screen and messages served between steps.
- **A position names text:** a logical line and a cell offset in it. Resizing keeps it, eviction makes it stale, and an
  offset past the line's end is on the line's last row (`grid/position.rs`, `locate_past`). A word lies in one logical
  line.
- **The window keeps one word request.** `SelectionState::span_requested` replaces the last one, and an answer with another
  id changes nothing.
- **The window never asks for `SpanKind::Line`:** a triple-click is local. It stays one step.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Where the walk's state lives | – | In the engine's opaque `WordWalk`: the class of the clicked character, both ends so far, which ends are still open, and the bound. | Re-asking `span` at each cut end needs no new type, but reads half of each step twice. If the cell at the cut was overwritten with a blank, it would also select the blanks that follow. |
| A word that never ends | Cut at 512 rows | The walk reads no further than the text held when it began: the click's offset plus every cell the terminal then held. A word that fills the history is selected whole. | A fixed row cap is today's bug with a larger number. No bound: a program printing without a break keeps the walk running, and the window's later queries waiting. |
| Output during the walk | – | The answer names the text still held. If the word's start was evicted, the range starts at the oldest cell held. If everything read was evicted, the answer is `None`: the click's own text is gone too, and the window drops the selection. | Restarting, as a search may: the word has not moved, only lost its start. |
| The text at a cut end changed between steps | – | That side ends there. | Following whatever is there now joins two unrelated pieces. |
| The user double-clicks again | Each span answered in turn | A newer span of the same terminal supersedes an unanswered one, which is answered `None` at once, as for a search. | Waiting out a walk nobody wants, up to 0.8 s at the largest history. |
| The user clicks once, or copies | – | The walk goes on, and its answer is ignored if it is no longer wanted. The bound keeps it short. | A cancel message is a wire change. Letting a selection request cancel it is wrong: Copy while the word is pending sends one, and the word is still wanted. |
| Folders in views | Read from `/proc` as each view is built | From the model, which the polls and folder events keep (500 ms shown, 2 s hidden). A view then changes only when the model does, so comparing it with the last one is exact. One `/proc` read per terminal per view goes away. | Marking the Overview on each observed change only: a folder visited between two polls can still stay on screen. |
| #81's parts path | Over 63 MiB: empty, with a notice | Not built (the flag above). | A wire change and a second way to answer, for a copy most programs cannot take. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh server-leftovers`, then `cd ~/Solutions/jetty-server-leftovers`
  (branch `plan/server-leftovers`) or use absolute paths. Never the EnterWorktree tool: it stops for a permission prompt.
  Never commit on `main`.
- **router-lock and everything before it in the server lane land first.** If one has not, stop and say so.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate can take an
  hour on this shared machine: between a task's commits, the touched crates' tests, clippy, fmt and doc are enough. The
  full gate runs at each task's end and in `land.sh`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests. The router takes no terminal lock, ever.
  Nothing here may block a PTY read loop or the render loop.
- New tests go in the new files named below: `session/queries/tests.rs`, `tests/queries.rs`, `tests/session.rs` and
  `tests/overview.rs` are past 400 lines.
- **In flight beside this:** one engine or UI session. ssh-paths may share `crates/jetty-term/src/query.rs`,
  `crates/jetty-server/src/query.rs` and `docs/engineering/jetty-vt/embedding.md`. Keep edits there additive, and rebase
  before landing.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **A double-click on a token `base64 -w0` or a minified file is still printing.** The answer comes, and holds at least
   what was there at the click. Pinned by `a_word_that_grows_as_it_is_read_ends`.
2. **The window is resized, or `clear` runs, during the walk.** No wrong text and no panic. Pinned by
   `the_text_may_move_between_steps`.
3. **Two quick double-clicks on one long word.** The second one's answer is what shows. Pinned by
   `a_newer_word_request_ends_the_older_walk`.
4. **A short word.** Same answer, one step, one lock, as today. Pinned by the existing span tests, which keep their values.
5. **A new tab in a shell with no OSC 7.** Its title is its folder in the first view, not `terminal`. Pinned by
   `a_new_tabs_first_view_names_its_folder`.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Confirm the order: `test -f crates/jetty-server/src/session/ops.rs`,
      `test -f crates/jetty-server/src/session/push.rs`, `test -f crates/jetty-server/src/session/test_support.rs`,
      `test -f crates/jetty-server/src/router/folders.rs`, `test -f crates/jetty-server/src/router/closing.rs`. Run
      `scripts/check.sh`; stop if it is not green. Record its counts.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-server crates/jetty-term crates/jetty-vt/src/query
      crates/jetty-vt/src/terminal.rs crates/jetty-core/src/model.rs crates/jetty-core/src/lifecycle.rs crates/jetty-config/src/io`.
      Read each diff and adjust the tasks with a ruling. Known: crash-notice gives `overview_view` one more argument;
      context-cwd replaces `observe_cwds` with `follow_folder`; router-lock's `Synced` waits for ops too.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n '\.span(\|\.stopped\|\bSpan\b' -- crates/jetty-vt crates/jetty-term crates/jetty-server tools`
      - `git grep -n 'cwd_of\|terminal_cwd\|known_cwd\|inherited_cwd\|io_cwd\|follow_folder' -- crates/jetty-server/src crates/jetty-core/src`
      - `git grep -n 'cwd_reads' -- crates`
- [ ] **#654:** `cargo test -p jetty-server --test overview --no-run`, then the built binary with `an_overflowing` 20 times,
      four copies at once. Record passes and failures. If one fails, read it before anything else: the cause above is then
      not the only one. Do not raise a limit.
- [ ] Re-check each **Keep** row of the two tables against the code. Drop one that an earlier plan fixed.

## Task 1: A word is read in steps until it ends (#396)

One compile unit: the engine's return type reaches the server.

- **Files:** `crates/jetty-vt/src/query/spans.rs`, `query/mod.rs`, `terminal.rs`, `lib.rs`, `tests/spans.rs`, new
  `tests/word_walk.rs`, `benches/history.rs`; `tools/vt-diff/src/engine/jetty/query.rs`; `crates/jetty-term/src/query.rs`,
  `lib.rs`, `tests/wire.rs`; `crates/jetty-server/src/query.rs`, new `query/span.rs` with new `query/tests/span.rs`.
- **Interfaces (produces):**
  - jetty-vt: `pub enum SpanStep { Done(TextRange), More(WordWalk) }`, in place of `Span`. `pub struct WordWalk` (`Clone,
    Debug, PartialEq, Eq`), its fields private. `Terminal::span(..)` keeps its arguments and returns
    `Result<SpanStep, QueryError>`. `Terminal::walk_word(&self, walk: &WordWalk, word_chars: &str, budget: usize) ->
    Result<SpanStep, QueryError>`.
  - jetty-term: `pub enum SpanStep { Done(PosRange), More(WordWalk) }`, where `WordWalk` wraps the engine's.
    `TermState::span(..) -> Result<SpanStep, QueryError>` and `TermState::walk_word(&self, walk, word_chars, budget)`.
  - jetty-server: `query/span.rs` holds what is left of a span, as `query/search.rs` does for a search:
    `fn step(&mut self, state: &TermState) -> Option<Answer>`.
- **Requirement, engine:**
  - The first step is today's: the `budget` rows centred on the click. If the word goes on past either side, it returns
    `More`. A line is always `Done`.
  - Each later step reads at most `budget` rows (and one more each side to look ahead): first toward older text, which
    eviction takes first, then toward newer text with the rows left.
  - The walk compares with the class of the clicked character, never with what is at the cut now. If the glyph at a cut end
    no longer has that class, that side is done.
  - It reads no row past the one that holds the bound (see the decision), which is an offset, so a resize does not move it.
  - The end so far is stale → `QueryError::Stale`. The start is stale → the range starts at the oldest cell held, and that
    side is done. The other screen is active → `OtherScreen`.
- **Requirement, server:** each step is one lock hold. `Gone` and `OtherScreen` answer `Span(None)`, as today.
- **Tests, `tests/word_walk.rs`** (helpers of `tests/support/`):
  - `a_walk_gives_what_an_unbounded_span_gives`: one word of about 40 rows at 5 columns, with wide characters that leave a
    leading spacer at a row's end, combining marks, half of it in history. From a cell in every row and for budgets 1, 2,
    3, 7, 40 and 41: the same range as with no budget, in at least `rows / budget` steps and at most two more. Also a long
    run of blanks, and one punctuation character (done at once). Breaks: read forward with no budget; return the first cut.
  - `the_text_may_move_between_steps`: after one step, each alone: enough output to evict the start → the range starts at
    the oldest cell held; enough to evict all → `Stale`; a resize to 9 then to 3 columns → the range's *text* is the whole
    word; `ED 3` (clear scrollback) with the end on screen → from the oldest cell held; the alternate screen →
    `OtherScreen`, and after leaving it the walk goes on; the cell at the cut overwritten with a blank, then with `(` → that
    side ends, and nothing after it is taken. Break: take the class from the cut cell.
  - `a_word_that_grows_as_it_is_read_ends`: after each step, feed twice the budget's rows of the same word. It ends within
    `2 * rows held / budget + 3` steps, and the range holds all the text that was held at the click. Again with the history
    full: at half the budget's rows a step, the range holds what is still held; at twice the budget's rows, it ends within
    the same steps, as a range or as `Stale`. Break: no bound.
- **Tests, `query/tests/span.rs`,** with `run` and `Guard`:
  - `a_word_longer_than_a_step_is_answered_whole`: 2,000 rows of one word, clicked in the middle: from its first to its
    last cell, in more than one step. Break: today's answer.
  - `a_word_evicted_between_steps_answers_what_is_held`: the start evicted → from `state.oldest()`; all evicted → `None`.
- `jetty-vt/tests/spans.rs`: every value stays; `a_word_span_says_it_stopped_at_its_budget` now sees `More`.
  `benches/history.rs`: `span/word_unbroken_10k_rows` keeps its id and measures the first step, as now; add
  `span/word_walk_10k_rows`, the whole walk.
- [ ] Red, implement, breaks, full gate, then `scripts/check-vt-reference.sh` (the gate does not build that tool).
      `BENCH=jetty-vt/history CASES=span/word_unbroken_10k_rows scripts/bench-ab.sh <the commit before this task>`: no more
      than 10% slower. Record the new case. On a busy machine write NOT MEASURED. Commit
      `fix(jetty-vt,jetty-term,jetty-server): a double-click takes a word longer than 512 rows whole` (`Refs #396`).

## Task 2: What the window sees of a long word (#396)

- **Files:** `crates/jetty-server/src/query.rs` (`supersedes`, module doc), `query/tests/search.rs`,
  `session/queries.rs` (doc), new `session/queries/tests/spans.rs`, new `crates/jetty-server/tests/long_text.rs`;
  `crates/jetty-protocol/src/messages/client.rs` and `server.rs` (docs only);
  `crates/jetty-ui/src/app/pointer_tests/selection.rs`; `docs/engineering/jetty-vt/embedding.md`.
- **Requirement:** a span supersedes an unanswered span of the same terminal. The wire docs say it: a span that a newer one
  of that terminal replaced is answered `None`.
- **Tests:**
  - `query/tests/search.rs`: `only_a_newer_search_of_the_same_kind_and_terminal_supersedes` gains the span rows: the same
    terminal yes, another terminal no, a span and a search no, a text and a span no, either way round. Its name loses
    "search".
  - `session/queries/tests/spans.rs`, on the fixture in `session/test_support.rs`, with a 5,000-row word built as
    `long_search` builds its terminal:
    - `a_newer_word_request_ends_the_older_walk`: one turn on request 1, then request 2: `Span { request: 1, range: None }`
      is written before any further step, then 2 is answered whole, and the counts are zero. With request 2 on another
      terminal, 1 is answered whole first. Break: leave spans out of `supersedes`.
    - `a_word_walk_keeps_its_place_before_a_sync`: span, `Sync`: `Synced` comes after the answer.
  - `tests/long_text.rs`, a scripted server with a 3,000-line scrollback:
    `a_double_click_on_a_word_that_fills_the_history_takes_it_all`: the word fills history and screen; a `Span` at a middle
    row gives `oldest` to the last cell, and a `SelectRange` of that range gives a text of exactly that many characters.
  - `pointer_tests/selection.rs`: `a_drag_inside_a_word_longer_than_the_screen_keeps_it_whole`: `double_click_held`, then a
    span from 100,000 cells before to 100,000 after the viewport; drags to the top and the bottom row keep the whole word.
    Expected to pass at once. Break: `drag_to` without the word.
- **Docs:** `embedding.md`, "Queries": "A span is one engine call" becomes the rule of this task and Task 1, in two
  sentences: a word is read in steps and bounded by the text held when it was asked.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(jetty-server): a second double-click ends the first one's walk` (`Refs #396`).

## Task 3: Two long selections and a slow window (#81)

A test only: it is expected to pass at once. If it fails before its break, the fix belongs here.

- **Files:** `crates/jetty-server/tests/long_text.rs`; `crates/jetty-server/src/copy.rs` (module doc).
- **Test:** `two_long_selections_outlive_a_slow_window`: `selection_limit` 1 MiB, `queue_budget.bytes` 64 KiB (as
  `select_all_over_the_frame_cap_keeps_the_window_connected` sets them), about 600 KB of text. A raw window (`raw_stream`,
  `send_hello`, `write_msg`) asks for the whole text twice and reads nothing. It then asks for three new tabs, each only
  once a second window's Overview shows the one before, so the router serves it while its session is stuck writing. Then it
  reads: both texts, whole and equal, in order, and a workspace view with four tabs. It was never dropped. Break: in
  `write_answer`, count the answer's `queued_size` before it is written.
- **Docs:** `copy.rs` says why one frame is enough: an answer never waits in the queue, so its size cannot drop the window,
  and over the limit the text is not copied and a notice says so.
- [ ] Break, full gate. Commit `test(jetty-server): two long selections do not drop a window that reads slowly`
      (`Refs #81`).

## Task 4: A view shows the folder the model holds (#124, #45)

- **Files:** `crates/jetty-core/src/model.rs`, `lifecycle.rs`; `crates/jetty-server/src/view.rs`, `view/decode_tests.rs`,
  `overview_view.rs`, `router/refresh.rs`, `router/overview_actions.rs`, `router/folders.rs` with `folders/tests.rs`,
  `router/paced_refresh/tests.rs`; `crates/jetty-platform/benches/proc_cwd.rs` (doc).
- **Interfaces:**
  - `Cwd::current(&self, live: impl FnOnce() -> Option<String>) -> Option<String>`: a reported folder, and `live` is not
    called; else `live()`; else the folder last observed. `inherited_cwd` and the router's folder read use it.
  - `ViewInputs` loses `cwd_of`, and the `CwdOf` type goes. `terminal_cwd(t, model)` is the model's folder.
- **Requirement:** when `follow_folder` records a changed folder, it also marks the Overview stale from output. No view
  reads `/proc`. `poll_busy_all` still observes before it asks whether titles changed.
- **Tests:**
  - `model.rs`: `the_current_folder_is_the_reported_one_then_the_live_one_then_the_last`: the four cases, and `live` is
    never called for a reported folder. Break: call it first.
  - `folders/tests.rs`, `RouterHarness`, terminals that report nothing, `set_cwd`, and a connection that receives the
    Overview:
    - `a_hidden_terminals_new_folder_reaches_the_overview`: a detached workspace, a folder outside any repository (the
      context service answers nothing), then the poll that reads hidden terminals: the next Overview carries the new folder
      and title. The same for a pane that is not its tab's focused one, in a shown window. Break: no mark.
    - `a_folder_left_before_the_poll_is_never_shown`: `/a` observed; `set_cwd("/b")`; a rename of the tab makes a view and
      an Overview; `set_cwd("/a")`; a poll. No view or Overview ever carried `/b`. Break: today's live read.
    - `a_view_reads_no_folder`: renaming a tab ten times leaves `cwd_reads` as it was.
    - `a_new_tabs_first_view_names_its_folder`: with `cwd()` giving a folder from the start, for a New Tab with and without
      `cwd_from`, a split and a scratch terminal. Break: skip the read at the spawn.
  - `paced_refresh/tests.rs`: `a_pending_window_reads_no_folder_per_event` and
    `shell_marks_while_pending_send_no_view_and_read_no_folder` set the folder and then read the title: let a poll observe it
    first. Their assertions stay.
  - `tests/session.rs`'s folder tests stay green unchanged (a folder only the OS knows still names the tab).
- [ ] Red, implement, breaks, full gate. `git grep -n 'io_cwd\|\.cwd(' -- crates/jetty-server/src` shows no reader in a view
      or a title. Commits `refactor(jetty-core): which folder is current is said once` (`Refs #45`) and
      `fix(jetty-server): the Overview follows a folder only the system knows` (`Refs #124`).

## Task 5: The small items left of #45

Three unrelated fixes, one commit each. None changes behaviour a user sees.

- [ ] **A push that wrote nothing is not counted** (`crates/jetty-server/src/session/push/tests.rs`):
      `a_push_that_wrote_nothing_is_not_counted`. On the session fixture, a snapshot that gives one row too large for a
      frame: nothing arrives at the peer, `seq` stays, the terminal owes a full update, and the next push may go at once.
      Then two terminals in one push, only the first too large: counted once, and one `FrameDone` frees it. Break: set
      `sent` whatever was written. Commit `test(jetty-server): a push that wrote nothing is not counted` (`Refs #45`).
- [ ] **The watcher** (`crates/jetty-config/src/io/watch/tests.rs`, `watch/target.rs`): in
      `watch_follows_a_retargeted_symlink`, each wait takes reloads until the wanted value comes or `WAIT` has passed in
      all, so a burst that splits in two cannot fail it. Break: drop `target.follow` from `burst_end`. A second watch that
      the system refuses is logged at `warn`, with the folder and the error, in `watch_dir` (no test: it needs the system to
      refuse). Commit `fix(jetty-config): a refused watch of a link's folder is logged` (`Refs #45`).
- [ ] **Test speed** (root `Cargo.toml`): time `cargo test -p jetty-render` (built, run three times) with the dev profile as
      it is, then with `zeno`, `vello_cpu`, `vello_common` and `font-types` at `opt-level = 3`. Keep only what makes the run
      at least 10% faster, and say on the list what it must hold: every crate that shapes or rasterises. If none does,
      change nothing and record the times. Commit, if any: `chore: the font crates that rasterise are optimised in tests`
      (`Refs #45`).
- [ ] Full gate at the end of the task.

## Task 6: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up that is closely related (these issues, the
      files changed here), needs no owner decision and takes about half a day or less. Land it with this work or as a second
      landing. Defer only what needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3
      session covers, or what is larger. File each deferred item as an issue and recommend it. Known candidates:
      - File: "A selection over 63 MiB is not copied", with the flag's reasons and what parts would need on the wire.
        Recommend it for later.
      - Do: split `crates/jetty-server/src/client.rs` at its queue (`Latest`, `Outbox`, `Inbox`), a pure move, if
        router-lock left it.
      - Do: split a file that this plan took past 400 lines, along its responsibilities.
      - Leave: #581, #263 (ssh-paths).
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and look for other
      plans that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded, and `scripts/check-vt-reference.sh`.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and the #654 runs, the measurements, each ruling.
      Commit `docs(plans): the server leftovers plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "…"`:
      - #396: "Landed in <sha>: a word is read in steps until it ends."
      - #81: "Landed in <sha>: …", naming what fixed each bullet, the test, and the issue filed for the limit.
      - #654: fixed in a1566146 (the cause measured in #652), with Task 0's runs.
      - #124 and #45: "Landed in <sha>: …", with the item table, so each dropped item keeps its reason.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: the walk's rules are in `query/spans.rs`'s docs and
      `embedding.md`, the folder rule in `view.rs` and `router/folders.rs`, the two item tables in their issues.
      `git grep -n 2026-12-15-server-leftovers`, de-link, delete the file, name the sha of its last version, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/server-leftovers` branch. Report the ledger, the counts and the issues
      filed.

## Ledger of rulings

### Starting point

- Base `1fb9075a`. The pre-flight gate ran 301 script tests and 7,561 Rust tests in 144 suites with zero
  failures and 41 ignored. Both overflow tests passed in 20 runs each, four copies at a time (40 passed, 0 failed).
  Commit `a1566146` already waits for each new tab's view. No budget change or retry was needed for #654.
- The server queue had already moved to `client/queue.rs` and the session now writes answers in `session/line.rs`.
  The folder poll still calls `observe_cwds`, which delegates to `follow_folder`. The push tests had split by
  topic. These changes moved the relevant checks without changing their requirements.
- The independent pieces shared one worktree. Each had focused checks and a deliberately broken case.
  The full gate ran on the combined changes before the local commits. A failure could therefore surface later
  than with a full run after each task.

### What changed and why

- #396. A word step scans at most 512 new rows. It also checks the glyphs at the unfinished ends and looks
  one row beyond each side. Rechecking the newer end while the older side uses the entire budget matters
  when a program overwrites the cut and restores it before the next step. Without the check, the selection
  can join unrelated runs. A changing line is bounded by the clicked offset plus the cells held at the first step.
  Only a newer span on that terminal replaces the previous span. The previous request still gets one answer.
- The server test selected and copied a 241,920-character word. The old answer began at offset 100,560.
  Tests also covered wide and combining characters, growing text, eviction, reflow, clearing history, the
  other screen, changes at both cuts, another click, dragging, and the order of a sync.
- #81. The slow reader pauses after 64 KiB, partway through the first of two 600,000-byte answers.
  Sending the tab commands immediately missed the deliberate fault because all three could arrive before
  the first write. Pausing mid-answer caught the fault. A system with an unusually large socket buffer
  can still buffer more than this test sends. Larger copies need a separate design (#705).
- #124 and #45. Folder precedence is shared. Views use the model and a change recorded by `follow_folder`
  marks the Overview stale, including a poll of a detached workspace. A missing terminal still permits a live
  lookup. The scratch terminal's first view has an id but no title, so the test checks its title in the Overview.
  The two paced tests let the poll observe a folder before checking the title. Their assertions stayed the same.
- #45. The oversized update test uses the real frame limit and checks both the empty and mixed push cases.
  The symlink test gives each expected setting one deadline across all reloads. Refusing the second watch
  now logs the folder and the error. An OS refusal was not forced.
- Split the word walk, span adapter and folder view tests into child modules as their files grew past 400 lines.

### Render test timing

Built first, then alternated `cargo test --locked -p jetty-render` with and without optimization level 3 for
`zeno`, `vello_cpu`, `vello_common` and `font-types`. Each run passed 120 tests, failed 0 and ignored 18.

| Series | Current (s) | Additional optimizations (s) |
|---|---|---|
| First | 1.663, 0.789, 0.942 | 1.347, 0.762, 0.851 |
| Repeat | 0.532, 0.619, 0.573, 0.580, 0.617 | 0.571, 0.558, 0.564, 0.615, 0.918 |

The median fell by 9.7% in the first series and 1.6% in the repeat. Neither met 10%, so the profile stays as it is.

### Word selection and verification

An initial comparison of `span/word_unbroken_10k_rows` found a regression from 456 to 1,205 µs for the first
step. Inlining the neighbouring glyph lookups did not recover it. Carrying only the cell position through
the loop and comparing each glyph with the original class did.

Five alternating rounds per side, medians in µs, on the release build of `jetty-vt/history`:

| First step | A | B | B/A | One-minute load, start to end |
|---|---:|---:|---:|---|
| Control, `8932ed72` against itself | 448.790 | 445.251 | 0.99 | 7.47 to 5.16 |
| Base `c711c4a4` against `8932ed72` | 447.071 | 444.048 | 0.99 | 5.16 to 6.84 |

Neither comparison showed a measurable change. The complete `span/word_walk_10k_rows` took 8.79 ms
across steps. These are engine timings, excluding socket and window work.

The rebase onto `c711c4a4` brought only icons. The gate on the final code passed 301 script tests and
7,578 Rust tests across 146 suites, with 0 failures and 41 ignored. The separate VT reference check passed
42 tests with 0 failures. The review found stale descriptions of supersession and the rows touched at a
cut. The query and session docs now describe both.
