# Router Without the Terminal Lock Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags (three, each with a default taken; answer before the task named):**
1. **A key or click sent right after a resize can reach the program before the resize (Task 4).** Only while that
   terminal's lock is held (one parsed read, reflow or search step), or while the window itself is not reading what the
   server sends it. It follows from the two approved designs: #411 keeps input on the router, #412 moves the resize off
   it. Keeping the order would make keys wait for the lock again.
2. **The latency trace's stamps are exempt from "one clock read per iteration" (Task 6).** #479 asks. Default: exempt.
   They are measurements, read only with `JETTY_LATENCY_TRACE=1`, and the turn's own reading would add the wait before
   the turn to every key's latency.
3. **No wait or log size becomes a setting (Task 7).** #413's ruling keeps the bounds and says to ask this once. Default:
   none. Each bounds a failure that a user cannot tune from a symptom.

**One session, two landings.** Tasks 1–2 (#411) change no order between commands and land alone. Tasks 3–7 (#412, #479,
#413) are the second landing. If the session must stop, stop after the first: `main` is sound there, and Tasks 3–7 make
a second session with this plan unchanged. Do not cut anywhere else: Task 3 is groundwork with no gain of its own, and
Task 4 without Task 5 leaves the orders across windows and upgrades unproved.

**Goal:** No window ever waits because another terminal is busy. The router takes no terminal lock: it encodes input from
published modes (#411) and hands scrolls and resizes to the asking window's session thread (#412). Every order a user can
see is stated below and has a test. A new ADR records the threads as they are (#413).

**Architecture:**
- **jetty-vt, jetty-term:** `InputModes`, a small copy of what the input encoders read. `SharedTerm` publishes it each
  time its lock is let go, so nobody can forget to.
- **jetty-server, router:** owns who may do what. It encodes and writes all input, in message order. It turns a scroll or
  a resize into a `TermOp` and queues it for the window's session.
- **jetty-server, session:** runs its ops in order, each under the terminal's lock, waited for in slices as a push waits.
- **One `OpTurn` per terminal,** shared by the router and every op: which window holds the terminal, and whether an
  upgrade has paused it. An op reads it under the terminal's lock, which is what makes the order between two windows safe.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency, no protocol change, no environment variable.

**Spec:** the issues, with their approved designs.
- #411: "`jetty-vt` gains `InputModes` … The router encodes from the published copy. Every PTY write stays on the router,
  so bytes keep the order they were typed in."
- #412: "The router keeps authorizing (`owned`, `shown_to`) and forwards each command to the client's session thread as a
  terminal op … a stuck lock stalls only that client." Ops are contained, budgeted, and keep answers in request order.
- #413: a new ADR, numbered at merge, that supersedes ADR-0011, with the thread list, and the 2026-12-13 bounds.
- #479: four clock reads inside an iteration, and the owner's question.

**Binding:** `docs/engineering/standards.md` §1.3, §1.4 (revised here), §2, §3, §6; ADR-0011 (superseded here), ADR-0037,
ADR-0043, ADR-0052 (revised here), ADR-0055 (revised here).

## Already done or changed since the issues were written

- **#412, "Resize still updates the preview size hold (`hold_preview_size`)":** obsolete. A preview no longer resizes
  anything (ADR-0043, 7a436a9c). `git grep hold_preview_size` finds nothing.
- **#411, the encoder list** lacks Paste Raw (`encode_paste_raw`), added since. It is the sixth encoder here.
- **#411, bracketed paste** is read in two places: `router/rerun.rs:80` and `router/restore.rs:280`. Both still live.
- **#411's parse bench cannot see the publication:** `pipeline.rs`'s `parse` feeds a bare `TermState`, with no lock.
  Task 1 adds an arm that can.
- **#411, "`docs/engineering/jetty-vt.md`'s input section"** is now `docs/engineering/jetty-vt/input.md`; the sentence
  that says the router encodes under the lock is in `jetty-vt/embedding.md` ("Host input is encoded by the server").
- Everything else in the four issues is live at 9d1090dc.

## Facts the tasks rest on (checked at 9d1090dc)

- **Every emulator lock on the router thread:** `input.rs:138`, `rerun.rs:80`, `restore.rs:280`, and `commands.rs:274`,
  `:282`, `:468` (through `TerminalIo::resize`) and `:487`. `takeover/peer.rs:167` is in the folder but runs on the takeover
  thread. `queries.rs:26`, `terminals/output.rs:76` and `takeover/old.rs:90` only clone the handle.
- **What the encoders read:** `Modes`, `KittyFlags` and `ScreenKind`, all `Copy` (`jetty-vt/src/terminal.rs:239-267`). No
  encoder reads the size or the viewport.
- **A resize changes one mode,** origin mode (`ops/resize.rs`), which no encoder reads. Scrolls change none.
- **The longest router stall today is a resize:** it reflows the whole history (10,000 lines by default) on the router.
- **A window remembers the size it sent for a terminal until a view without that terminal arrives**
  (`jetty-ui/src/mirror.rs:161`). Views coalesce, so a window can lose a terminal, get it back and never know. A resize
  must therefore not be dropped merely because its terminal left the window for a moment.
- **Positions on the wire name text, not rows on screen** (`Pos`), so a selection or search reads the same text whatever
  is scrolled or resized before it runs.
- **`s.terms` is set in one place,** `refresh.rs:89`, and every command's right to a terminal comes from it.
- **Dropping a terminal's handle kills its program** (`io.rs:487`), so an op must not keep one alive, or drop the last
  one while it holds the terminal's lock (the scripted drop parses what waited: it would deadlock).
- **`RouterHarness` windows have no session:** an op stays in the window's inbox until the test takes it.

## The orders a user can see

"Locked" means another thread holds that terminal's lock. Each row is a promise; its test is in the last column.

| # | Order | Promise | Test |
|---|---|---|---|
| 1 | Keys, text, pastes, focus reports, clicks | Reach the program in the order sent, whole, never mixed, locked or not. All are written by the router, one message at a time | `input_keeps_its_order_while_the_terminal_is_locked` |
| 2 | A paste, then keys | The paste's last byte (with its closing bracket) comes before the next key's first | same |
| 3 | A mode change by the program, then a key | **Bound on staleness:** a key uses the modes of the last *finished* read. Modes are published before the lock is let go, so before any window, event or reply can show what that read did. A key pressed in answer to anything on screen is never encoded with older modes | `modes_are_published_before_anyone_hears_of_the_output`, `a_key_after_a_frame_uses_that_frames_modes` |
| 4 | A resize, then output | The program's redraw is parsed at the new size: emulator and PTY change under one lock hold, as today | `resize_changes_the_state_and_later_output_is_parsed_at_the_new_size` (exists) |
| 5 | A resize, then a key | Not promised while locked (flag 1). The key never waits; the resize follows | `typing_does_not_wait_for_the_terminal_lock` |
| 6 | Scrolls and resizes from one window | In the order sent, each once | `ops_run_in_the_order_sent` |
| 7 | A scroll, then a selection, search or link query | The query reads the same text either way, and runs after the scroll. A scroll sent *after* a long search does not wait for it | `a_selection_after_a_scroll_reads_its_text`, `a_scroll_overtakes_a_running_search` |
| 8 | Any of these, then `Sync` | `Synced` comes after every op and answer before it | `synced_waits_for_ops` |
| 9 | A scroll or resize, then the terminal ends or is closed | Nothing happens to it. The close never waits for the op | `command_after_terminal_exit_is_harmless` |
| 10 | A resize by window A, the tab moves to B, B resizes | B's size wins, however late A's session runs. An op is dropped once another window has held the terminal since | `a_late_resize_from_the_old_window_is_dropped` |
| 11 | A tab leaves and comes back to one window | Its ops still apply, so the size the window believes in is the terminal's | `a_resize_survives_a_round_trip` |
| 12 | Ops waiting when an upgrade starts | None runs once the screens are read. After an abort they run first, then the held commands. On success they go: each new window sends its size and starts at the live screen | `an_op_waiting_at_an_upgrade_runs_after_an_abort` |
| 13 | Focus out, key, focus in | As row 1. A program that turns focus reports on is served from its next finished read | `input_keeps_its_order_while_the_terminal_is_locked` |

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Who publishes the modes | – | `SharedTerm` itself, each time its lock is let go, by any holder. #411 has the reader publish after each parse and flush; one more place that changes the state (an adopted screen, a later op) could then forget. | Reader only: one line less work per snapshot, and a rule every future writer must remember. |
| Where the copy is read | – | `SharedTerm::input_modes()`. #411 puts it on the terminal port, but every port gives its `SharedTerm`, so a second method could only disagree. | A port method that each of six implementations repeats. |
| The cell | – | A small `Mutex`, held for one copy, as every other shared slot here. Lock order: terminal, then cell. | Packing the modes into one atomic: 37 bits to keep in step with the engine, to save nanoseconds. |
| What an op holds | – | A `Weak` handle. Nothing it waits for keeps a closed terminal's PTY open or its program alive. | A strong handle: a stuck window delays a closed program's hangup. |
| Two windows and one terminal | The router serialises them | The op is valid only while its window is the last to have held the terminal, checked under the terminal's lock. | A counter bumped on each leave: drops a resize the window believes was applied (see the facts). No check: a stuck window's old size can stay for good. |
| `TerminalIo::resize` | Takes the lock itself, with no bound | Takes `&mut TermState`: the caller holds the lock. A session can wait in slices, and nobody can block in it by accident. | Keeping it: a session waiting in a resize answers nothing, not even a close. |
| An upgrade with ops waiting | None can wait | They are held, not waited for. The router's turn gets no new wait, a stuck window cannot stop an upgrade, and an abort loses nothing. | Draining them first: a third bounded wait in that turn, and an abort when a window is hung. |
| A flood of scrolls on a locked terminal | Stalls everyone | One pass runs at most the ops queued when it began, then pushes and queries get their turn. | A window could starve its own screen. |
| Drag-resizes that pile up | Each applied | Each applied, in order. The queue budget bounds them. | Skipping to the newest is faster but changes what the program sees; a follow-up if measured. |
| Trace stamps (#479) | Undecided | Exempt (flag 2), as is a blocking wait's own bound (`wait_for_writers`, the exit's waits). ADR-0052 is revised in place: the repo's rule since the issue asked for a superseding one. | – |
| Interleaving tests | – | A seeded random test of two sessions and the router's side, one step at a time (Task 5). Every shared decision is made under a terminal's lock, so a step is a lock hold and this covers the orders that exist. Not `loom`: it needs its own mutexes in place of `parking_lot` through three crates, a new dependency, to check one atomic read under a lock. | – |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh router-lock`, then `cd ~/Solutions/jetty-router-lock` (branch
  `plan/router-lock`) or use absolute paths. Never the EnterWorktree tool: it stops for a permission prompt. Never commit
  on `main`.
- **handover-exit, saved-state, crash-notice, context-cwd and workspace-moves land first.** If one has not, stop and say so.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate can take an
  hour on this shared machine: between a task's commits, the touched crates' tests, clippy, fmt and doc are enough. The
  full gate runs at each task's end and in `land.sh`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. **No sleep as synchronisation:** a test holds a terminal's lock with
  `shared().try_lock_for(LIVENESS)`, as `tests/queries.rs`'s `Locking` does, and knows an op was reached because a later
  message (a view, a notice) arrives while the lock is held. Always release before asserting, so a regression fails
  instead of hanging.
- Nothing new blocks the PTY read loop: the publication is one copy. The router waits for no terminal lock, ever.
- `session/tests.rs`, `session/queries/tests.rs`, `feed/tests.rs`, `tests/queries.rs`, `tests/upgrade.rs` and
  `router/input/tests.rs` are past 400 lines: new tests go in the new files named below.
- **In flight beside this:** one engine or UI session. ssh-paths waits for this plan. The two may share
  `docs/engineering/standards.md` and `crates/jetty-vt/src/lib.rs`: keep edits additive and rebase before landing.
  server-leftovers follows in this lane and works in `session.rs` next.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **An op that never runs.** Every op ends as applied, dropped for a named reason, or gone with its window, and is
   uncounted once. A held one must not spin the session. Pinned in Tasks 4 and 5.
2. **A `Synced` that comes too early or never.** The tab bar waits on it, and so do most server tests. Pinned by
   `synced_waits_for_ops`, also while held, and by `a_close_while_an_op_waits_ends_the_window`.
3. **vim after `:q`, or a shell after a full-screen program:** arrow keys right after the prompt appears use the shell's
   modes. Pinned by row 3's two tests.
4. **A hung window** (stopped, its socket full) with a resize waiting, then its tab taken by another window. Pinned by
   `a_late_resize_from_the_old_window_is_dropped`.
5. **A very long history and a window drag:** other windows type on. Measured in Task 7.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Confirm the order: `test -f crates/jetty-server/src/router/closing.rs`,
      `test -f crates/jetty-server/src/router/folders.rs`, `test -f crates/jetty-server/src/router/crash_protection.rs`,
      `test -f crates/jetty-server/src/router/test_support/logs.rs`. Run `scripts/check.sh`; stop if it is not green.
      Record its counts.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-server crates/jetty-pty crates/jetty-term crates/jetty-vt/src/input
      crates/jetty-vt/src/terminal.rs docs/adr docs/engineering`. Read each diff and adjust the tasks with a ruling. Known:
      context-cwd adds `TerminalIo::cwd_is_canonical` and workspace-moves `shell_replaced` (neither takes a terminal lock;
      check), and a close now looks at `foreground_pid` and one `/proc` name on the router.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'shared()\|\.with(|\|try_lock_for' -- crates/jetty-server/src crates/jetty-pty/src`. A new lock on the
        router thread joins Task 2 or 4.
      - `git grep -n 'fn resize(&self\|io\.resize\|h\.resize' -- crates apps tools`;
        `git grep -n 'impl TerminalIo for' -- crates apps tools`
      - `git grep -n 's\.terms = \|AdoptSpec {\|Outgoing::' -- crates`
      - `git grep -n 'Instant::now()\|SystemTime::now()\|monotonic_ns' -- crates/jetty-server/src`
      - `git grep -n 'ADR-0011\|0011-server' -- . ':!docs/adr' ':!docs/superpowers'`
- [ ] Ask for the owner's answers to the three flags if the issues do not have them; build the defaults otherwise.

## Task 1: The modes are published as the lock is let go (#411)

- **Files:** new `crates/jetty-vt/src/input/modes.rs`, `input/mod.rs`, `terminal.rs`, `lib.rs`, `tests/input.rs`;
  `crates/jetty-term/src/input.rs`, `ports/shared.rs`, `lib.rs`, `benches/pipeline.rs`; new
  `crates/jetty-pty/src/feed/tests/modes.rs`.
- **Interfaces (produces):**
  - `jetty_vt::InputModes` (`Clone, Copy, Debug, Default, PartialEq, Eq`): `encode_key`, `encode_text`, `encode_paste`,
    `encode_paste_raw`, `encode_focus`, `encode_mouse` with `Terminal`'s signatures. `Terminal::input_modes(&self) ->
    InputModes`. `Terminal::encode_*` delegate to it: one implementation. `Default` is a fresh terminal's.
  - `jetty_term::InputModes`: the same six over the wire types, and `bracketed_paste(&self) -> bool`.
    `TermState::input_modes(&self)`; `TermState::encode_*` delegate.
  - `SharedTerm::input_modes(&self) -> InputModes`: never takes the terminal's lock. Both doors (`with`, `try_lock_for`)
    publish before the lock is released, also when the holder panics. The module doc gains the third door and the lock
    order.
- **Bench first, as its own commit:** `pipeline.rs` gains `parse/text/shared_4k`: the text payload through
  `SharedTerm::with` in 4 KiB reads. The publication can then be measured against that commit.
- **Tests:**
  - `jetty-vt/tests/input.rs`, `input_modes_encode_like_the_terminal`: DECCKM, a kitty push, the alternate screen, 1007,
    SGR mouse, 1004, 2004, LNM and modifyOtherKeys, each alone and all together: every encoder gives `Terminal`'s bytes;
    `InputModes::default()` gives a fresh terminal's. Adversarial: kitty flags pushed with the feature off; flags pushed on
    the alternate screen, then left. Break: leave the screen kind out.
  - `shared.rs`:
    - `input_modes_never_take_the_terminal_lock`: the lock held here; another thread's `input_modes()` comes back over a
      channel within `LIVENESS`. Break: read through `with`.
    - `every_way_out_of_the_lock_publishes`: after `with`, after a guard's drop, after a closure that sets a mode and then
      panics, and after the whole state is replaced. Break: publish in `with` only.
  - `feed/tests/modes.rs`, on the `Script` source and fixture of `feed/tests.rs`:
    - `modes_are_published_before_anyone_hears_of_the_output`: a sink that reads `input_modes()` in `damaged` and `events`,
      a batch of two reads with a mode in each, and a mode beside a shell mark: each call sees every mode of the batch.
      After the first read, before the second, the first mode is already published (the source's `read` looks). Break:
      publish once per batch, after the sink.
    - `a_released_update_publishes_too`: a mode set inside a synchronized update that the timeout ends.
  - jetty-pty `tests/pty.rs` is past 400 lines, so `tests/input_modes.rs`: `input_modes_follow_the_program`: a real `sh`
    prints `\e[?2004h` and waits; `bracketed_paste()` turns true within the deadline.
- **Docs:** `jetty-vt/input.md` names `InputModes` in one sentence.
- [ ] Bench commit, red, implement, breaks, full gate. Then
      `BENCH=jetty-term/pipeline CASES=parse/text/shared_4k scripts/bench-ab.sh <the bench commit>` (first the A/A run, with
      `HEAD`) and `cargo bench -p vt-diff --bench feed`: no case over 10% slower. On a busy machine write NOT MEASURED.
      Commits `test(jetty-term): a bench parses through the shared terminal`,
      `feat(jetty-vt): the modes the input encoders read, as a copy` and
      `feat(jetty-term): a terminal publishes its input modes as its lock is let go` (`Refs #411`).

## Task 2: The router encodes input without the lock (#411)

- **Files:** `crates/jetty-server/src/router/input.rs`, `rerun.rs`, `restore.rs`; new
  `crates/jetty-server/tests/terminal_lock.rs`; `docs/engineering/jetty-vt/embedding.md`.
- **Requirement:** `write_encoded` and its callers take `&InputModes`. The re-run and the held command read
  `bracketed_paste()` from it. Reach checks, containment (`guarded_in`), held presses and status stay as they are.
- **Tests,** `tests/terminal_lock.rs`, on scripted terminals; `Locking` moves there from `tests/queries.rs` into
  `tests/common/locking.rs`:
  - `typing_does_not_wait_for_the_terminal_lock`: lock `t`. Its window sends a key, then `NewTab`; another window types and
    opens a tab. Both views arrive and both terminals have their bytes **while the lock is held** (`take_written` needs no
    lock). Break: today's `write_encoded`.
  - `input_keeps_its_order_while_the_terminal_is_locked`: modes 1004, 2004, 1000 and 1006 on, then locked. Focus out, `a`, a
    paste of `MAX_PASTE` bytes, `b`, Paste Raw, a click and its release, text, focus in. After the views come, the bytes
    are exactly those, in order. Adversarial: the same events from the window and from a second window that previews the
    terminal, in turn: the order of the router's inbox, which a `Sync` after each fixes.
  - `a_key_after_a_frame_uses_that_frames_modes`: `\e[?1hX` in one output; once the window's screen shows `X`, Up is sent:
    `\eOA`. Then `\e[?1lY` and `\e[A`. The same with the kitty flags and with the alternate screen's wheel (1007).
  - `a_rerun_does_not_wait_for_a_locked_terminal`, in `router/rerun/harness_tests.rs`: its prompt has come, the terminal is
    locked by the test: a tick at the fallback types it. The held command the same, in `router/restore/` (a new file if
    its test file is past 400 lines). Break: `shared().with`.
  - `router/input/tests.rs` and `tests/input.rs` stay green unchanged.
- **Docs:** `embedding.md`: the paragraph says where the modes come from, and the bound of row 3.
- [ ] Red, implement, breaks, full gate. Commit `perf(jetty-server): a keystroke does not wait for the terminal's lock`
      (`Refs #411`).
- [ ] **First landing:** rebase onto `main`, `scripts/check.sh`, `scripts/land.sh`; record its sha. Close #411 with it. The
      worktree stays.

## Task 3: A resize under the caller's lock, and handles an op can hold (#412)

No behaviour change. One compile unit, then one pure move.

- **Files:** `crates/jetty-term/src/ports/spawn.rs`; `crates/jetty-pty/src/io.rs`, `testing/terminal.rs` and the three tests
  that call `resize`; `crates/jetty-server/src/router/terminals.rs`, `commands.rs`, `test_support.rs`,
  `tests/isolation.rs`, `tests/keeper.rs`; then `session.rs`, new `session/push.rs` with `push/tests.rs`.
- **Interfaces:**
  - `TerminalIo::resize(&self, state: &mut TermState, cols: u16, rows: u16) -> Result<(), PtyError>`: "`state` is this
    terminal's own, locked by the caller for the whole call, so the program's redraw is parsed at the new size."
  - `Terminals` holds each terminal as `Arc<dyn TerminalIo>` (from the spawner's `Box`), so an op can hold a `Weak` one.
    `get`, `iter` and the drops stay. `leave_to_keeper` still forgets its handles: check that no strong copy can reach zero.
- **Pure move:** what pushes (`Scratch`, `push*`, `write_pushed`, `snapshot`, `WriteOutcome`, `write_update`) goes to
  `session/push.rs`, and their tests with them, names unchanged. `session.rs` is 852 lines and Task 4 adds to it.
- [ ] Change, gate. Same test names before and after (`cargo test -p jetty-server --lib -- --list`, sorted, module paths
      stripped: `diff` prints nothing). Commits `refactor(jetty-term): a terminal is resized under its caller's lock` and
      `refactor(jetty-server): a session's pushes have their own file` (`Refs #412`).

## Task 4: Scrolls and resizes run on the window's session (#412)

- **Files:** new `crates/jetty-server/src/term_op.rs`; `client.rs`, `session.rs`, new `session/ops.rs` with `ops/tests.rs`,
  `session/queries.rs`, new `session/test_support.rs` (the fixture of `queries/tests.rs`); `router/commands.rs`,
  `terminals.rs`, `terminals/output.rs`, `queries.rs` (doc), `test_support.rs`; `tests/terminal_lock.rs`.
- **Interfaces:**
  - `term_op.rs`: `enum TermAct { Resize { cols: u16, rows: u16 }, Scroll(i32), ScrollToBottom, ScrollTo(Pos),
    ScrollToOffset(u32) }`, with `fn what(&self) -> &'static str` giving today's names for the log.
    `struct TermOp`: the terminal, the window, the act, its `SharedTerm`, `Weak<dyn TerminalIo>` and `Arc<DamageMap>`.
    Task 5 adds its `Arc<OpTurn>`.
  - `Terminals::op(&mut self, t, w, act) -> Called<TermOp>` (contained: `shared()` may panic).
  - `Outgoing::Op(TermOp)`; `Outbox::op(&self, op: TermOp) -> bool`, counted like a query until it is done;
    `Latest::uncount_op`.
  - `RouterHarness::ops(&mut self, w: u64) -> Vec<TermOp>`; `sent` keeps the ops it meets for it.
- **Requirement, router:** each of the five commands checks reach as today (`Reach::Workspace`), builds the op and queues it.
  A window over its budget is marked overflowed, as for a query. `resize` and `move_viewport` go.
- **Requirement, session:**
  - An op taken from the queue runs before any later query step or push, after the ops before it. If it is taken during a
    lock wait (a push, a query step, another op), it runs as soon as that wait's work is done.
  - Its lock is waited for with `lock_responsive`, so messages are written, queries join their line and a close ends the
    wait.
  - Under the lock: skip it if its terminal has ended (the `Weak` is dead) or this session has stopped reading it. Run the
    act contained. A panic goes through `stop_reading(t, what, …)`.
  - After the guard is dropped, and only then, mark the damage: always for a resize, `Scroll` and `ScrollToBottom`, and for
    the other two when the viewport moved, as now. The strong handle is dropped last. Uncount, then write what waited.
  - `Synced` is written once every op *and* query handed over before its `Sync` is done. A query never waits for a later op,
    nor an op for an earlier query.
  - One pass runs at most the ops that were queued when it began.
- **Tests,** `ops/tests.rs`, on the moved fixture:
  - `ops_run_in_the_order_sent`: `Scroll(5)`, `ScrollToBottom`, `Scroll(2)`, a resize, `ScrollToOffset(3)` while locked; on
    release the offset is 3 at the new size. Break: run them newest first.
  - `synced_waits_for_ops`: op, `Sync`, locked: no `Synced`, though a notice sent after both is written. Released: `Synced`,
    and the op is applied by then. Then query, `Sync`, op, `Sync`: first `Synced` after the answer, second after the op.
    Break: write it when no query waits.
  - `a_scroll_overtakes_a_running_search`: from `long_search` (`queries/tests.rs:371`), one step taken, then a scroll: it is
    applied before the search answers.
  - `a_flood_of_ops_leaves_room_for_a_push`: ops fed on every lock wait; a pending update of another terminal is still
    written. Break: loop until the queue is empty.
  - `a_panicking_op_stops_that_terminal_only`: the router is told once, the next op of that terminal is skipped, another
    terminal's runs, `Synced` still comes, and the counts are zero. Adversarial: the exit was handled between the two.
  - `an_op_on_an_ended_terminal_is_skipped`: the handle dropped while the op waits for the lock: no resize reaches it, and
    the session holds no handle afterwards (`Weak::strong_count`). Also with a scripted terminal that is paused with output
    waiting, the op's copy being the last: no deadlock. Break: drop the handle before the guard.
- **Tests,** `tests/terminal_lock.rs`, real sessions:
  - `router_stays_responsive_while_a_terminal_lock_is_held`: for each of the five commands: locked, send it, then
    `NewTab`; another window types and resizes its own terminal. All of that is done while the lock is held; the command is
    applied after release. Break: run the act on the router.
  - `a_selection_after_a_scroll_reads_its_text`: locked; `Scroll`, `SelectRange`, `Sync`: the text, then `Synced`, and the
    offset moved.
  - `resize_of_a_background_terminal_applies`: a background tab, a hidden scratch terminal, and one another window previews
    (which gets a full update at the new size).
  - `command_after_terminal_exit_is_harmless`: locked; a resize, then `CloseTerminal`: the view without the tab comes while
    locked. Again with the program exiting by itself.
  - `a_close_while_an_op_waits_ends_the_window`: locked; `Scroll`, `Sync`, close the last tab: `Synced`, then
    `WindowClosed`, while locked.
  - `terminal_ops_count_against_the_queue_budget`: from `a_window_flooding_queries_without_reading_is_dropped`, with scrolls.
  - `tests/isolation.rs`, `tests/session.rs`, `tests/overview.rs`, `tests/security.rs` and `tests/upgrade/held.rs` stay
    green unchanged (a `Sync` after a resize still means it was applied).
- [ ] Red, implement, breaks, full gate. `git grep -n 'shared().with\|try_lock_for\|\.resize(' --
      crates/jetty-server/src/router ':!*tests*' ':!*test_support*'` prints only `takeover/peer.rs`, or nothing. Commit
      `perf(jetty-server): scrolls and resizes wait for a terminal on the window's own thread` (`Refs #412`).

## Task 5: The orders across windows, and across an upgrade (#412)

- **Files:** `term_op.rs` with `term_op/tests.rs`, `router/refresh.rs`, `terminals.rs`, `takeover/old.rs`, `takeover.rs`
  (doc), new `router/op_order_tests.rs`, new `session/ops/random_tests.rs`, new `tests/upgrade/ops.rs`,
  `tests/terminal_lock.rs`; ADR-0055.
- **Interfaces:** `OpTurn`, one `Arc` per terminal in `Terminals`, a copy in each op: `fn held_by(&self, w: WindowId)`, `fn pause(&self)`, `fn resume(&self)`,
  `fn ready(&self, w: WindowId) -> Ready`, `enum Ready { Run, Wait, Gone }`. `ready` is asked **only under the terminal's
  lock**; its doc carries the argument: B's op is handed over after `held_by(B)`, so once B's op has had the lock, A's
  later hold of it sees B.
- **Requirement:**
  - Where a view gives a window its terminals (`s.terms`), each terminal that entered is `held_by` that window, before any
    command of it can be allowed. Leaving changes nothing.
  - `Router::begin_takeover` pauses every terminal's ops once every reader is paused and before the takeover thread starts.
    `Router::resume`, the one way back, resumes them. A `Wait` op stays first in its session's line. The session then
    sleeps as usual: the `UpgradeAborted` or the replayed command that follows wakes it.
- **Tests:**
  - `router/op_order_tests.rs`, `RouterHarness`, ops taken with `ops` and run by the test:
    - `a_late_resize_from_the_old_window_is_dropped`: window 1's resize; the tab goes to window 2 (as
      `move_tab_to_window_2`, `input/tests.rs`); 2's resize runs, then 1's: 2's size stays, and 1's op is `Gone`. The same
      for a scroll, and for a switch of workspace, a detach then an attach, and Move Tab to Workspace. Break: no `held_by`.
    - `a_resize_survives_a_round_trip`: out and back to window 1 before its op runs: applied. And 1 → 2 → 1 with 2's op late:
      1's size. Break: a counter bumped on leaving.
    - `a_detached_terminals_last_resize_applies`.
  - `tests/terminal_lock.rs`, `terminal_op_after_tab_moved_is_harmless`: locked; A resizes and then drops its tab, B claims
    it and resizes; A's view without the tab comes while locked, so A's op was already waiting. Released and both synced:
    B's size. Break: ask `ready` before the lock.
  - `tests/upgrade/ops.rs`, with `Older`:
    - `an_op_waiting_at_an_upgrade_runs_after_an_abort`: lock the terminal, send a resize, then a scroll of another one, and
      wait for a notice that follows; request the upgrade (scripted readers pause at once, locked or not). The state part
      cannot be read while locked: release it. Once the state part is in, the terminal still has the **old** size. A resize
      sent during the handoff is held. Abort: the first resize is applied, then the second; `Synced` after both. Break: no
      `pause`.
    - `an_op_waiting_at_an_upgrade_goes_with_its_success`: `Ready`: every window gets `Relaunch`, the `Synced` owed first.
    - `an_upgrade_does_not_wait_for_a_hung_window`: a window that reads nothing, its socket full, with an op behind it: the
      handoff reaches its state part within `LIVENESS`.
  - `session/ops/random_tests.rs`, `random_orders_keep_the_promises`: 200 seeds of 300 steps with a small generator, as
    `jetty-core`'s `lifecycle/invariants/random.rs` has, naming the seed on a failure. Two sessions, one real `OpTurn` and
    terminal. A step is one of: a window that holds the terminal hands over a resize or scroll; the terminal changes
    window; a session runs its next op; an upgrade pauses or resumes. Checked after every step: ops of one window ran in
    order, none ran paused, none of a window that does not hold it ran. Once all is drained and resumed: if the holder sent
    a resize since it last took the terminal, that is its size; nothing is left counted. Breaks: each half of `ready`.
- **Docs:** ADR-0055, "Every bound" and the pause: ops waiting are held, not waited for, with a `## Revisions` entry.
  `takeover.rs`'s `Paused` paragraph says the same in one clause.
- [ ] Red, implement, breaks, full gate. Commits
      `fix(jetty-server): a window's late scroll or resize cannot undo the next window's` and
      `fix(jetty-server): scrolls and resizes that wait are held through an upgrade` (`Refs #412`). Until both are in,
      Task 4 is not landable.

## Task 6: One clock read per iteration (#479)

- **Files:** `damage/pending_events.rs`, `router/terminals/output.rs`, `router/commands.rs`, `router/panics.rs` (the two
  callers), `router/terminals.rs`; `session/push.rs`, `session.rs`; `crates/jetty-term/src/ports/spawn.rs`,
  `crates/jetty-pty/src/{adopt,io}.rs`, `testing/terminal.rs` and the tests that build an `AdoptSpec`; ADR-0052.
- **Interfaces:** `PendingEvents::take(&self, t, out, now: Instant)`; `Terminals::{take_events, discard_events}(.., now)`.
  `push(now: Duration)` gives every terminal `self.epoch + now`. `AdoptSpec::now: Instant`: "the time a screen handed over
  is parsed at".
- **Tests:**
  - `router/op_order_tests.rs`'s neighbour `router/clock_tests.rs`, `an_overflow_warning_follows_the_turns_clock`: overflow a
    slot at `at(0)`, 1 s later and 11 s later (`WARN_EVERY` is 10 s), with the log capture of `test_support/logs.rs`:
    warned, not, warned. Break: `Instant::now()`.
  - `push/tests.rs`, `every_terminal_of_a_push_gets_one_now`: two terminals, a snapshot that records its `now`: both are the
    epoch plus the push's. Break: today's read.
  - jetty-pty, beside `a_scripted_spawner_adopts_with_the_screen_handed_over` and for the real spawner in `tests/adopt.rs`:
    a screen of `\e[?2026h` with `now` an hour ahead: `sync_deadline()` is `now` plus 1 s.
- **Docs:** ADR-0052, revised in place: the three breaches go, the exemptions are named (trace-only stamps; a blocking
  wait's own bound), with the old text under `## Revisions`.
- [ ] Red, implement, breaks, full gate. Task 0's clock grep now lists only `moment.rs`, `name_seed`, the trace, the waits
      named, the handshake and tests. Commit `fix(jetty-server): an iteration reads the clock once` (`Refs #479`).

## Task 7: The ADR, and the gain (#413, #411, #412)

- **Files:** new `docs/adr/NNNN-server-threads-and-who-takes-the-terminal-lock.md` (the next free number when this lands);
  ADR-0011 (status line only); `docs/engineering/standards.md` §1.4 and "Async runtime"; the code comments Task 0's ADR grep
  found; `ports/shared.rs`, `session.rs`, `client.rs` and `router/commands.rs` module docs; `tests/flood_echo.rs`.
- [ ] **The ADR.** Write what is there, from
      `git grep -n '\.name(' -- crates/jetty-server/src crates/jetty-pty/src crates/jetty-agents/src crates/jetty-context/src crates/jetty-config/src crates/jetty-platform/src apps/server/src apps/keeper/src`,
      not from #413's list, and check each item of that list against it.
      - Decision: the threads per terminal, per window and per server, what each owns, and how it ends; the keeper and the
        tray helper as processes. No async runtime.
      - Who takes a terminal's lock: the reader, per read; a session, for a push, a query step or an op; the takeover
        thread. The router never. Lock order: the terminal, then the published modes or the damage owner; never the other
        way. What the router may still wait for: one `ioctl` and small `/proc` reads.
      - "The orders a user can see", as that table, with the tests' names.
      - The bounds of the owner's ruling of 2026-12-13, each read from its constant, not from the issue; and the answer to
        flag 3.
      - Alternatives: ADR-0011's, by reference, with the separate PTY read thread named: measured slightly faster, rejected
        as the per-read hand-off. "A performance fix that needs it is the owner's to decide." Plus this plan's table: input
        on the session thread, a strong handle, a counter, draining before an upgrade, `loom`.
- [ ] **The gain.** The proof is `typing_does_not_wait_for_the_terminal_lock` and
      `router_stays_responsive_while_a_terminal_lock_is_held`: they fail on the old code. The number: `flood_echo.rs`
      (ignored, run by hand, asserts no time) gets a phase `reflow`: a second window resizes a terminal with a full default
      history between 80 and 160 columns, without pause, while echoes are timed in the first. Run it on a release build
      here and, with the same test file, at the commit before Task 1, three times each. Expected: the maximum falls from
      about one reflow to the quiet phase's. Record both tables and the load average. On a busy machine write NOT MEASURED.
      The release gate is not part of this plan (#404).
- [ ] Full gate. Commits `test(jetty-server): an echo timed beside another window's reflow` and
      `docs(adr): the server's threads, and who takes a terminal's lock` (`Refs #413`).

## Task 8: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up that is closely related (these issues, the
      files changed here), needs no owner decision and takes about half a day or less. Land it with this work or as another
      landing. Defer only what needs an owner ruling, a hand check, an upstream post or a new design, what another wave-3
      session covers, or what is larger. File each deferred item as an issue and recommend it. Known candidates:
      - Do: split `client.rs` (743 lines) at its queue (`Latest`, `Outbox`, `Inbox`), a pure move, if server-leftovers has
        not started.
      - File as `perf`, if Task 7's numbers show it: skip a resize that a later one in the same line replaces.
      - Comment on #404: what the release gate should compare for this change (latency, throughput).
      - Leave: #581, #81 (selections in parts, server-leftovers), #263 (ssh-paths).
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and look for other
      plans that touched these files. Run Task 4's grep again: a rebase can bring a new lock to the router. Take the ADR's
      number now. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded. Then run the tests that depend on order 50 times: build
      with `cargo test -p jetty-server --no-run`, then run `terminal_lock` and the `session` unit tests in a loop, two copies
      at once so threads compete (no busy loops: other sessions share this machine). Report passes and failures.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts, the three answers, each ruling, the measurements.
      Commit `docs(plans): the router lock plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close N --comment "Landed in <sha>: <one line>"` for #412 (naming flag 1's order), #413 and #479.
      #411 was closed at the first landing.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: the orders, the decisions and the alternatives are in
      the new ADR; `OpTurn`'s argument in its doc. `git grep -n 2026-12-15-router-lock`, de-link, delete the file, name the
      sha of its last version, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/router-lock` branch. Report the ledger, the counts and the issues filed.

## Ledger of rulings

Executed 2026-12-16, base 1f4ee2fa, in one session with two landings. First landing: 89674809 (Tasks 1–2, #411 closed).
The second branch rebased onto d0a9851b (frame-allocs, no shared file). The owner added two commits of their own on the
branch, kept as they are: c00db4eb (the step-3 upgrade test, #699, #700) and 3eb49085 (the client queue's own module,
the planned `client.rs` split).

**Gates.** Task 0 at 1f4ee2fa: 141 suites, Passed: 7455, Failed: 0, ignored 41. Before the first landing: 143 suites,
Passed: 7469, Failed: 0. Red once at e88696e2: `a_step_3_upgrade_keeps_every_program_and_a_window_attaching_meanwhile_starts_no_server`
(1,190 of 1,200 at 48 at once: the counter missed when typing raced the resize, and the relaunch sometimes found the new
server already listening). After c00db4eb: 1,200 of 1,200 at 48 at once, load up to 164. At 3b363605: 144 suites,
Passed: 7561, Failed: 0, ignored 41; the same at a3cd8cc8 after the final review's fixes.

**The order tests 50 times, two copies at once** (load 32 → 14): `terminal_lock` 100 of 100 runs (Passed: 400,
Failed: 0), `terminal_ops` 100 of 100 (Passed: 700, Failed: 0), the session unit tests 100 of 100 (Passed: 5800,
Failed: 0).

**The owner's three flags** took their defaults (approved 2026-12-15). Flag 1 as built is wider than its wording: a key
or a click sent right behind a resize is not ordered after it even on a free terminal (two threads, and a resize
reflows the history before it sets the PTY's size). ADR-0060 says so. Keeping the order would put input on the session
thread, where a key waits for the lock again.

**Rulings** (deviation — why — cost if wrong):
- `capture_logs` (`router/test_support.rs`) stands in for `test_support/logs.rs` — that file never existed — none.
- Implementers ran the touched crates' checks; the controller ran `scripts/check.sh` after each task — the plan allows
  it between commits — a red gate is found one step later.
- `jetty_vt::InputModes` has a `bracketed_paste()` getter, so the wire type keeps one copy — the brief listed none —
  one public engine method.
- `a_released_update_publishes_too` became `a_held_update_does_not_hold_back_its_modes` — the engine applies modes at
  the parse, so a timeout's own publication cannot be isolated — none.
- `TermState::encode_*` removed rather than kept as delegates — no caller left, and they invited encoding under the
  lock — none.
- An op taken in during a push's lock wait runs after the whole push, not between its terminals — one paced batch —
  an op waits for the rest of its own window's push, never another window's.
- A pass of ops runs between `turn_with`'s drain and its query step — so an op runs before any later query — none.
- `session/line.rs`, one numbered line of queries, ops and `Sync`s, not in the plan — `Synced` and the order between
  kinds become one comparison — none.
- A scroll or resize still waiting when the server closes its window is dropped and logged; after a detach or a cut it
  is not promised (it may run late or be lost) — the close waits for no lock, and the next window to show the terminal
  sends its own size — a detached program keeps an old size until a window shows it. Rejected: one try without waiting
  of each terminal's last resize at the close (still misses a locked terminal and a socket that just ends).
- `lock_responsive` drains at most what is queued at its look — a flooded window could miss a free lock (27 of 960
  loaded runs of the flood test before, 0 after); no deterministic test — none known.
- A view marks every terminal it gives a window as held by it, not only those that entered — cannot miss a return —
  none.
- Op tests in `tests/terminal_ops.rs`, input tests in `tests/terminal_lock.rs` — the first file passed 400 lines —
  none.
- The old code's echo times came from a `git archive` export under `target/`, not a second worktree — the session's
  auto mode refused a forced worktree removal — none.
- ADR-0039 revised (the router took `with`) beyond the plan's files — it had become false — none.
- No perf issue for skipping a resize a later one replaces — echoes beside the reflows fell to the quiet level, each
  resize 3.4–4.1 ms — a drag over a huge history may lag that window's own updates (named on #404).

**Measurements.**
- `parse/text/shared_4k` against the bench's own commit: A/A 0.94, A/B 0.97, both "no measurable change" (n=5, load
  7.1 → 3.3). `cargo bench -p vt-diff --bench feed`: NOT MEASURED (the base differed from itself by up to 54%).
- `tests/flood_echo.rs`, `reflow` phase, release builds, three runs each, load 4–5 of 32 CPUs: slowest of 100 echoes
  beside another window's reflows, old 3.6 / 6.0 / 5.4 ms, new 0.33 / 0.13 / 0.99 ms; the quiet phases' slowest 0.18 to
  1.09 ms.

**Filed:** #701 (a start folder on a dead mount stops the router), #702 (a window that loses a terminal and gets it back
between two views keeps a stale size), #703 (the takeover thread failing to start has no test). Commented: #404.
