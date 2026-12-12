# Server Sync on Close Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A window the server closes still gets the answers it was owed: every query handed over before the close is
answered, and every `Synced` behind them is written, before the last message. And the held-command test stops
timing out under load, because the router asks one question where it asked two.

**Architecture:**
- **Close answers the line first (#454).** Today a session handed `Outgoing::Close` writes the last message and
  returns at once, from two places: `Session::handle` and `lock_responsive` in `crates/jetty-server/src/session.rs`.
  Whatever still waits in `Queries` (queries and the `Sync`s behind them) is dropped. Both arms now call one
  function. It answers every waiting query empty (`Query::empty`, as for a superseded or refused query), writes each
  `Synced` in its place in the line, then writes the last message. It takes no terminal lock, so a close never
  waits on a PTY reader.
- **One busy question (#455).** `Router::poll_busy` (`router.rs`) asks the status board's last poll sample and
  falls back to asking the terminal now. `Router::answer_held` (`router/restore.rs`) asks only the sample. Before
  the first poll after a restore (`Intervals::busy_poll`, 500 ms), a window can be told `ForegroundBusy { busy: true }`
  while `answer_held` decides "not busy" and types the held command into the running program. The test hits this
  when, under load, its `set_foreground` lands between the router writing the attach's workspace view and the
  attach's `poll_busy`. One board method answers both.
- **Not changed:** the wire (no `PROTO_VERSION` change; only the rustdoc of `ClientMsg::Sync` and
  `ServerMsg::Synced` gains the close case). `jetty-ui`. A connection cut without a last message.

**Tech Stack:** Rust 1.100, edition 2024; crossbeam-channel 0.5. No new dependency.

**Spec:** issues #454 and #455. Read each with `gh issue view <n> --comments`; the issue wins where this plan is
silent. Sync's contract: roadmap `docs/superpowers/plans/2026-12-09-review-00-roadmap.md` ("Names plans 13 to 19
share") and the rustdoc on `ClientMsg::Sync` (`crates/jetty-protocol/src/messages/client.rs`). How queries are run:
the module docs of `crates/jetty-server/src/router/queries.rs`, `session.rs` and `session/queries.rs`.
**Binding:** `docs/engineering/standards.md` §2 and §3; ADR-0006 (vocabulary).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| What a close does to a `Sync` still waiting | Dropped with the query ahead of it. The client waits forever (#454, about 1 run in 50 under load). | **Answered, before the last message.** Sync promises an answer once the router has handled every earlier message of the connection. The close was caused later, or by another window, so the `Sync` is owed. The router queued it before the close, so its `Synced` goes on the wire ahead of `WindowClosed` or `HandedOff`. A `Sync` the router reads after it closed the window gets no answer: the last message ends the connection. Both cases go into the rustdoc. | Document "a close cancels it". Every waiting client (tests, tools, `jetty-e2e`) must then count `WindowClosed` as the answer to every outstanding `Sync`. The barrier's guarantee gets an exception, and end-to-end tests must keep avoiding queries. |
| Queries still waiting for the closing window | Dropped with no reply. This contradicts the "answered with exactly one …" rustdoc on every query message and `router/queries.rs` ("answers every query exactly once"). | **Answered empty, in line order, before the `Synced`s behind them.** Empty means `Query::empty()`, the same answer a superseded, refused or panicked query gets: `SelectedText` with empty text, `Span`/`Link` `None`, `SearchResult` `Gone`, no matches. It is bounded and takes no lock. `jetty-ui` ignores an empty `SelectedText` (`route_selected_text` in `crates/jetty-ui/src/selection.rs`), so the clipboard is untouched. | **Run each one to its end first:** the close then waits on a long search or a locked terminal. Past `close_grace` (2 s) the watchdog cuts the connection, and the window reports a lost server instead of exiting. **Drop them but still write the `Synced`:** the `Synced` then vouches for replies that never came, and the rustdoc stays false. |
| #455: fix the router or only the test | `answer_held` asks only the poll sample; the busy flag falls back to asking now. | **Fix the router:** one `StatusBoard::shell_in_foreground` that both call. The window then never sees "busy" while its held command runs anyway. This is a user-visible fix: a held command answered within one `busy_poll` of a restore can be typed into a program today. | **Test only** (`sync` after the attach, before `set_foreground`, so "busy" can only come from a poll). The test passes, the mismatch stays, and it needs a new issue. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh server-sync-close`. Never commit on `main`. TDD: every new
  check is shown failing once before it is trusted. A test that pins today's behaviour is shown failing by a
  temporary break of the code it pins, then reverted. The gate is `scripts/check.sh`; report counts
  ("Passed: N, Failed: 0"). If the keeper tests fail on a missing `target/debug/jetty-keeper.d`, that is #436: run
  `cargo build -p jetty-keeper-app` once and re-run.
- Touch only `crates/jetty-server`, the two Sync rustdoc blocks in `crates/jetty-protocol/src/messages/{client,server}.rs`,
  and `tests/e2e`. **No wire change.** If a task finds it must change the wire, stop and ask the owner
  (`PROTO_VERSION` rules, `crates/jetty-protocol/src/lib.rs`). This plan runs in parallel with plan 18
  (`jetty-ui` overview) and a `jetty-ui` loose-ends plan: no `jetty-ui` file is edited.
- Conventional Commits scoped by crate; stage by path. `Fixes #454` on Task 1's last commit, `Fixes #455` on
  Task 2's commit, `Refs` otherwise.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings" (as plan 17 did) and report it.
- No behaviour change beyond the decisions table. A user-visible difference found on the way is pinned by a test of
  today's behaviour and recorded as a ruling; a bug found is a new issue.
- The closing task (Task 3): rebase onto `main` (look for other plans that touched the same files),
  `scripts/check.sh` green with counts, then the session lands itself with `scripts/land.sh`, comments on and
  closes the issues with the landed sha, and removes its worktree and branch.
- Standards: no `unwrap`/`expect` outside tests except documented invariants; `thiserror` in libraries; nothing blocks a PTY read loop or the
  router (the close path takes no terminal lock); no sleep as synchronisation in tests (wait on state: `Sync`, a
  held terminal lock, channels with deadlines); ADR-0006 vocabulary.

## Review Focus

1. **A close while the session waits for a terminal lock for a push, not a query**, with queries waiting (a PTY
   reader holding a long batch). It goes through the same `lock_responsive` arm as a query's wait, so both call
   one function. *Pinned in Task 1 by `a_close_while_a_query_waits_for_its_lock_answers_it_first` and by the
   integration test, where the session may be in either wait.*
2. **A close behind a refused query, or one on a terminal that exited or panicked.** It is answered empty with no
   lock. *Task 1, test (a) includes a refused query and asserts no step ran.*
3. **A client that stopped reading when the close comes.** The answers' writes fail or block. The session ends with
   the write error, never a panic, and `close_grace` still bounds it. *Task 1, test (c).*
4. **The queue budget after a close.** Each answer and `Synced` uncounts what it held (`queued_msgs` back to 0).
   *Asserted in Task 1, test (a).*
5. **A held command answered before the first poll while the shell owns the foreground.** It must still run at once.
   *Pinned in Task 2's second test.*

## Out of scope

- **A connection cut without a last message** (the client let go, its queue overflowed, `remove_client`'s
  hangup). Nothing is answered and the client sees the end of the stream, as
  `sync_fails_at_once_when_the_server_closes` (`crates/jetty-server/tests/harness.rs`) already pins. The rustdoc
  says so.
- **The Overview's busy flag** (`overview_now` in `router/overview_actions.rs`) reads only the poll sample. It is a
  display that catches up at the first poll, and no action keys on it. Unchanged.
- **`jetty-ui`'s handling of `Synced`.** The app ignores it; the window sends no `Sync`. Plan 18 and the `jetty-ui`
  loose-ends plan own `jetty-ui`.

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record the counts and every answer
      below in the ledger.
- [ ] See what moved since this plan was written (base `e2722e68`):
      `git log --oneline e2722e68..main -- crates/jetty-server tests/e2e crates/jetty-protocol/src/messages`.
      Re-read any change to the files below before relying on this plan's line references.
- [ ] Re-locate what the tasks name:
      `git grep -n 'Outgoing::Close' -- crates/jetty-server/src/session.rs` (2 hits at `e2722e68`: `handle` ~243,
      `lock_responsive` ~663); `grep -n 'fn closing' crates/jetty-server/src/session.rs`;
      `grep -n 'get no answer' crates/jetty-server/src/session/queries.rs` (the module-doc line this plan replaces);
      `git grep -n 'foreground_is_shell(' -- crates/jetty-server/src/router.rs crates/jetty-server/src/router/restore.rs`
      (`poll_busy` with the ask-now fallback, `answer_held` without);
      `grep -n 'loses the answer' tests/e2e/tests/connection.rs` (the comment Task 1 rewrites).
- [ ] Check that the router takes no terminal lock on the `CloseTerminal` → exit → close path. The new integration
      and end-to-end tests hold the terminal's lock across it. Run `git grep -n 'shared().with\|state.with' -- crates/jetty-server/src/router`.
      At `e2722e68` the hits are scroll, input encoding, `answer_held`'s run, the re-run service, and
      `TerminalIo::resize`, none of them on the close path. If a Task 1 test still hangs at `WindowClosed` with the
      lock held, the router does take it. Then release the guard right after sending `CloseTerminal` in those two
      tests, keep the session tests as the deterministic pins, and record a ruling.
- [ ] Try to reproduce #455 before any fix, for the ledger only (not a gate): run Task 2's 200-run loop once and
      record how many runs failed.

## Task 1: A close answers its waiting queries and Syncs first

- **Issue:** #454.
- **Files:** Modify `crates/jetty-server/src/session.rs` (both `Outgoing::Close` arms, `closing`, module doc),
  `crates/jetty-server/src/session/queries.rs` (new method, module doc),
  `crates/jetty-server/src/session/queries/tests.rs`, `crates/jetty-server/tests/queries.rs`,
  `crates/jetty-protocol/src/messages/client.rs` and `server.rs` (the `Sync`/`Synced` rustdoc only),
  `tests/e2e/tests/connection.rs`.
- **Requirement:** When the session takes `Outgoing::Close(last)`, from either arm, it writes in this order: an empty
  answer to every query waiting in `Queries` and each waiting `Sync`'s `Synced`, in their order in the line, then
  `last`. Then it ends as today (an `io::Error` that ends the session; `ConnectionAborted` when every write
  succeeded, else the write's error). No query is stepped and no terminal lock is taken. Each answer and `Synced`
  uncounts its budget as it does today (`write_answer`, `write_synced`). A selection answered empty at close gets no
  "too large" notice.
- **Interfaces:**
  - `Queries::answer_all_empty(&mut self, stream: &mut SharedStream, latest: &Latest) -> io::Result<()>`
    (`session/queries.rs`): empties the line, oldest first.
  - `closing(stream: &mut SharedStream, queries: &mut Queries, latest: &Latest, last: &ServerMsg) -> io::Error`
    (`session.rs`, replacing today's `closing`). Both arms call it. `lock_responsive` already holds every argument.
  - Rustdoc, appended to both Sync blocks (same text in each): "When the server closes the window, a `Sync` it
    handled before the close is still answered, before the last message (`WindowClosed` or `HandedOff`). Every query
    before it is answered first, empty if it had not finished. A `Sync` read after the close gets no answer: the
    last message ends the connection. A connection cut without a last message answers nothing." The query messages'
    "exactly one" sentences become true and are not edited.
  - Module docs: `session/queries.rs` replaces "Queries still pending when the window is closed get no answer" with
    the rule above. `session.rs`'s paragraph on queries gains one sentence. `router/queries.rs` is unchanged (it is
    already true).
- **Tests** (all but (c) fail today):
  - (a) `a_close_answers_every_waiting_query_and_sync_before_the_last_message` in `session/queries/tests.rs`.
    State: `fixture()`, plus the long search on a 5000-line terminal that `synced_waits_for_a_running_query`
    builds. Queue the search and `out.sync(7)`; `turn_with` once (one chunk; the search is unfinished). Then queue a
    refused text query (`Query::new(t2, None, whole(..), 100)`), `out.sync(8)` and `out.close(ServerMsg::WindowClosed)`.
    `turn_with` again with a counting step. Assert: it returns `Err` with kind `ConnectionAborted`; the step count
    did not grow during that turn. The peer reads, in order, `SearchResult { request: 1, outcome: Gone }`,
    `Synced { id: 7 }`, `SelectedText` with empty text, `Synced { id: 8 }`, `WindowClosed`. `f.queued() == 0`.
  - (b) `a_close_while_a_query_waits_for_its_lock_answers_it_first` in the same file. State: as
    `a_query_superseded_while_waiting_for_its_lock_gives_up_the_wait`, a guard held on the terminal and
    `query_step_with` on a scoped thread. Hand over `search(1)`, hold the guard, queue `out.sync(3)` and
    `out.close(WindowClosed)`, run the step. Assert it returns within 10 s with the lock still held, and release the
    guard before asserting so a regression fails, not hangs. The result is `Err`; the peer reads
    `SearchResult { request: 1, outcome: Gone }`, `Synced { id: 3 }`, `WindowClosed`.
  - (c) `a_close_to_a_window_that_stopped_reading_ends_the_session` (adversarial; passes today, as today's close
    writes to the dropped peer and returns the write's error). Hand over a query, drop the peer (`f.peer`), queue
    `out.close(WindowClosed)`, `turn_with`. Assert `Err` and no panic. Once `answer_all_empty` exists, show it failing
    once by temporarily `expect`ing the first answer's write there, then revert.
  - `a_window_closed_while_a_query_waits_answers_it_and_its_sync_first` in `crates/jetty-server/tests/queries.rs`.
    State: `Locking::start()`, `attach`, `print_needle`, the guard as `the_synced_follows_every_earlier_reply` takes
    it. Send `search_needle(&a, t, 2)`, `select_msg(t, needle)`, `Sync { id: 7 }`, then `CloseTerminal` of the
    window's only terminal. `wait_for` until `c.window_closed`, collecting `barrier_label`; then drop the guard.
    Assert the labels are `["search 2", "selected ", "synced 7"]`.
  - `a_window_closed_behind_a_query_gets_its_answer_and_synced_first` in `tests/e2e/tests/connection.rs`. State:
    `attached(&server)`, and `script(&server, term).shared()` locked with `try_lock_for(Duration::from_secs(5))`.
    Send `span(term, 1)`, `Sync { id: 1 }`, `CloseTerminal { term }`. `wait_until` the state is not `Ready`, then
    drop the guard. Collect `try_iter()`. Assert: the `barrier_order` labels are `["span 1", "synced 1"]`; the last
    item is `Incoming::End(ConnState::Closed)`; there is exactly one end. Rewrite the doc of
    `a_window_the_server_closes_handles_what_came_first`: its parenthetical claim that a pending query's answer and
    `Synced` are lost is now false. Point to the new test instead.

- [ ] Write the five tests. Run `cargo test -p jetty-server --lib session::queries` and see (a) and (b) fail on
      the peer's first read (`WindowClosed` where the answer belongs); (c) passes (record it). Run `cargo test -p jetty-server --test queries a_window_closed_while`
      and `cargo test -p jetty-e2e a_window_closed_behind`: both fail on the missing labels.
- [ ] Implement `Queries::answer_all_empty` and the new `closing`; route both arms through it. Update the two
      module docs and the two rustdoc blocks.
- [ ] Run `cargo test -p jetty-server`, `cargo test -p jetty-protocol` (golden tests unchanged) and
      `cargo test -p jetty-e2e`; record counts. Run the e2e test 50 times in a row
      (`for i in $(seq 50); do cargo test -q -p jetty-e2e a_window_closed_behind || break; done`); record the count.
- [ ] Commit the server side and the docs:
      `fix(jetty-server,jetty-protocol): a window's close answers its waiting queries and Syncs first` (`Refs #454`).
      Then the e2e test and the comment: `test(jetty-e2e): a window closed behind a query gets its answer and Synced`
      (`Fixes #454`).

## Task 2: The held command and the busy flag ask one question

- **Issue:** #455.
- **Files:** Modify `crates/jetty-server/src/router/status/board.rs`, `crates/jetty-server/src/router.rs`
  (`poll_busy`), `crates/jetty-server/src/router/restore.rs` (`answer_held`), `crates/jetty-server/tests/restore.rs`.
- **Requirement:** `answer_held` counts a terminal as running a program exactly when `poll_busy` would send
  `busy: true` for it: the last poll's sample, else asked of the terminal now. The second condition,
  `CommandPhase::Running`, stays. The terminal call is the one `poll_busy` makes today (`foreground_pid` and
  `shell_pid` on the handle, unguarded).
- **Interfaces:** `StatusBoard::shell_in_foreground(&self, t: TerminalId, h: &dyn TerminalIo) -> bool`:
  `foreground_is_shell(t)`, else `shell_owns(t, h.foreground_pid(), h.shell_pid())`. `poll_busy` calls it.
  `answer_held` calls it through `self.terminals.get(t)` (a terminal the router no longer holds counts as not busy,
  as today). If the board must not name `TerminalIo`, take `ask: impl FnOnce() -> (Option<u32>, u32)` instead and
  record a ruling.
- **Tests:**
  - `a_held_command_waits_for_a_program_the_first_poll_has_not_seen` in `tests/restore.rs` (fails today). State: as
    `a_held_command_waits_while_a_program_runs` (`crashed_layout`, `TestServer::scripted_in`), with
    `cfg.intervals.busy_poll = Duration::from_secs(3600)` so no poll ever samples. Attach an Overview first
    (`attach_with(&server, AttachTo::Overview)`, `SubscribeOverview`, `wait_overview` until `crashed` shows, as
    `restored_workspaces_wait_detached_in_the_overview` does). Then `set_foreground(Some(PROGRAM))` on every id in
    `spawner.specs()` (assert 2: the Overview starts none). Then `server.connect()`, `wait_workspace`, and
    `wait_until` `busy[t] == Some(true)` (the attach's `poll_busy`, asked now). Send `AnswerHeld { run: true }` and
    `c.sync()`. Assert: a notice contains "held command waits"; the view still holds the command;
    `written(&spawner, t)` does not contain `echo held-` (other bytes a spawn writes do not matter).
  - `a_held_command_runs_at_once_when_the_shell_owns_the_foreground_before_the_first_poll` (adversarial; passes
    today). The same state without `set_foreground`. After `AnswerHeld { run: true }` and `c.sync()`: no such
    notice, the held command is gone from the view, and `written(&spawner, t)` contains `echo held-$((40+2))`. Show it failing once by
    temporarily making `shell_in_foreground` return `false`, then revert.
  - `a_held_command_waits_while_a_program_runs`: replace `wait_until("the notice", …)` with `c.sync()` and an
    assertion on `c.notices`, so a regression fails at once instead of after `LIVENESS`; its `wait_until` on the
    busy flag stays (that is state). No other change.

- [ ] Write the tests. Run `cargo test -p jetty-server --test restore held_command`: the first fails (no notice;
      the command was typed), the others pass.
- [ ] Implement `shell_in_foreground`; call it from `poll_busy` and `answer_held`. Run
      `cargo test -p jetty-server`; record counts.
- [ ] The issue's "Done when": 200 runs in a row under load. Build once and take the binary's path:
      `BIN=$(cargo test -p jetty-server --test restore --no-run 2>&1 | sed -n 's/.*Executable .*(\(.*\))$/\1/p')`.
      Then run it at twice the core count:
      `seq 200 | xargs -P "$(( $(nproc) * 2 ))" -I{} "$BIN" a_held_command_waits_while_a_program_runs --exact --quiet 2>&1 | grep -c '1 passed'`.
      Expected `200`. Run the same loop for `a_held_command_waits_for_a_program_the_first_poll_has_not_seen`.
      Record both counts, and Task 0's count from before the fix, in the ledger.
- [ ] Commit: `fix(jetty-server): a held command and the busy flag ask the same question` (`Fixes #455`).

## Task 3: Close the plan

- [ ] `git tag backup/server-sync-close-pre-rebase HEAD`, then `git -c rerere.enabled=false rebase main`. Re-read
      every file both sides changed: `git diff --name-only <old-base>..main -- crates/jetty-server crates/jetty-protocol tests/e2e`.
      Plan 18 may have changed names `tests/e2e` imports from `jetty_ui`. Rebuild; run `scripts/check.sh`; record
      every count ("Passed: N, Failed: 0").
- [ ] Write "## Ledger of rulings" into this file (base sha, each ruling with its reason and cost if wrong, the
      200-run counts) and commit it (`docs(plans): the server sync-on-close plan's ledger of rulings`,
      `Refs #454`, `Refs #455`).
- [ ] Land with `scripts/land.sh` from the worktree; record the `land: LANDED <sha> on main` line. Comment on and
      close #454 and #455 with that sha (`gh issue close <n> --comment "Landed in <sha>: …"`). File a new issue for
      each bug found on the way. Remove the worktree and the `plan/server-sync-close` branch. Report the ledger.

## Ledger of rulings

Executed 2026-12-12 (base main 273ed58d; main did not move, so the closing rebase was a no-op). Each ruling: what,
why, cost if wrong. No follow-up issue filed: no bug or user-visible difference was found beyond the two fixes.

- Task 0: nothing in `crates/jetty-server`, `tests/e2e` or the protocol messages moved since e2722e68; every line
  reference held. The router takes no terminal lock on the `CloseTerminal` → exit → close path, and the lock-held
  fallback for the integration and e2e tests was not needed. Gate before any change: Passed: 4989, Failed: 0.
- #455 before the fix: `a_held_command_waits_while_a_program_runs`, 200 runs at `-P 2*nproc`: 187 passed, 13 failed.
- T1-a: the 5000-line search setup is one test helper, `long_search`, shared by test (a) and
  `synced_waits_for_a_running_query`; (a) and (b) also assert the `ConnectionAborted` kind — cost: a test-only
  refactor to undo.
- T1-b: test (c) passed before the fix, as planned; it failed with BrokenPipe under a temporary `expect` on the first
  answer's write, then passed once reverted. The e2e close test: 50 of 50 in a row.
- T2-a: `StatusBoard::shell_in_foreground` takes `&dyn TerminalIo` (the board may name the port), not an `ask`
  closure — cost: a signature change if the board must later stay port-free.
- T2-b: the implementer's first 200-run pass gave 199 of 200 for each test, with the failure's output not kept. 2000
  runs with every failure's output kept (five rounds of both tests, two of them with both loops at once, 4×nproc
  processes) gave 2000 of 2000; the issue's "200 in a row under load" is met — cost if wrong: a rarer flake survives,
  and its next sighting goes to a new issue with its output.
- F-1: after the final review, `answer_held` asks the busy question only for a run (a drop never needed it; before the
  first poll it cost a foreground ioctl). No behaviour change — cost: none.
- Parked, by the final review's triage (left as is): no session test closes during a push's lock wait (the same
  `lock_responsive` arm and call as test (b)); `HandedOff` as the last message is not exercised (`closing` does not
  branch on it); entries left in the line after a failed close write stay counted (the link's budget is consumed with
  the connection); `foreground_is_shell` (the sample, `Option`) and `shell_in_foreground` (the answer, `bool`) keep
  their near names, documented apart.
- Gate after the last commit: Passed: 4996, Failed: 0, Ignored: 30.
