# Upgrade Follow-ups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close the follow-ups the "Upgrade…" feature left: remove the Overview's "Held by an older build" section,
fix the upgrade's bugs and edge cases, carry the launch target across an upgrade, fix the step-3 start race, fill the
test gaps and do the tidy-ups.

**Architecture:** Mostly the old server's side of the handoff (`crates/jetty-server/src/router/takeover/old.rs`):
it tells the windows `Upgrading` first, drains the writers before it pauses the readers, and holds (not drops) what
arrives during the handoff, replaying it after an abort. Held windows get a `Relaunch` too, and without the layout the windows
that do not survive are sent `WindowClosed`; the layout format records which workspaces a window showed, so the new server can hold a
default attach until the relaunched windows are back. The keeper retires `End`, bounds a takeover and lets go of a
terminal it cannot copy. No new dependency; one `PROTO_VERSION` bump; `KEEPER_PROTO` and `TAKEOVER_PROTO` unchanged.

**Tech Stack:** Rust; `postcard` wire (`jetty-protocol`); `crossbeam-channel`; `rustix` (only in `jetty-platform`);
egui (`jetty-ui`). Check versions in `Cargo.lock`, never from memory.

**Spec:** `docs/adr/0055-the-upgrade-as-built.md` (ADR-0055), with the issues #510, #512, #513, #515, #516, #518, #519,
#520, #523 (`gh issue view N --comments`) and the owner's rulings in the comments on #515, #516 and #519. Read
ADR-0055, ADR-0037 and ADR-0053 before Task 1. #522 (the file-size review, §1.3) is Task 20; #514 is the owner's check after landing (Closing
notes).

## Global Constraints

- **Worktree:** `scripts/new-worktree.sh upgrade-follow-ups` (creates `~/Solutions/jetty-upgrade-follow-ups` on
  branch `plan/upgrade-follow-ups`). `main` takes no commits; the closing task lands with `scripts/land.sh`.
- **Identity:** every commit as `Ben Page <744035+ben-page@users.noreply.github.com>`; check with
  `git log -1 --format='%an <%ae>'`. Never write git config.
- **Staging:** stage by path; never `git add -A` or `git add .`. Read `git show --stat` after each commit.
- **Gate:** `scripts/check.sh` passes before every commit. Report counts from cargo's `test result:` lines
  ("Passed: N, Failed: 0"), never "tests pass" or an exit code alone. Show each new test failing once before the change
  that makes it pass.
- **Code rules (standards):** no `unwrap`/`expect` outside tests except a documented invariant; `thiserror` in
  libraries, `anyhow` only in `apps/*`, `tools/*` and tests; `jetty-core` stays pure; `unsafe` only in
  `jetty-platform`, per item, with `// SAFETY:`; nothing blocks a PTY read loop or the render loop; no per-frame
  allocation on hot paths.
- **ADR-0052:** time is passed in as `now`. The router reads the clock once per turn (`Moment`); the keeper's timers
  take the `now` its main loop passes; UI state machines take `now`. The existing in-turn clock reads in
  `wait_for_writers` are #479's breach: do not add more.
- **ADR-0053:** no file or process I/O on the UI thread; `jetty-ui`'s `layering` test holds it.
- **The upgrade's bounds (ADR-0055, "Every bound"), unchanged unless a task says so:** `PAUSE_WAIT` 2 s;
  `TAKEOVER_STATE_WAIT` 10 s (`Intervals::takeover_wait`); `STORE_WAIT` 5 s; `RELAUNCH_FLUSH` 2 s; `RELEASED_WAIT`
  1 s; the new server's `TAKE_OVER_WAIT` 2 s and the starter's 60 s; `ORPHANS_WAIT` 2 s; `OLD_EXIT_WAIT` 5 s;
  `LOCK_WAIT` 10 s; `SOCKET_FREE_WAIT` 2 s; `DAEMON_WAIT` 2 s; `STARTER_WAIT` 75 s; `KEEPER_ASK_WAIT` 2 s;
  `UPGRADING_WAIT` 30 s; `AWAIT_SERVER` 20 s; `CLIPBOARD_READ_WAIT` 300 ms; `CarriedText::MAX_TEXT` 1 MiB. This plan
  adds: `REATTACH_WAIT` 30 s (Task 11), `TAKEOVER_BOUND` 60 s (Task 13), `HOOK_STOP_WAIT` 1 s (Task 14), and at most
  `HELD_COMMANDS` 64 commands and `MAX_PASTE` bytes of text held per window (Task 6). It removes the keeper's
  `KILL_WAIT` (Task 2). Every new wait is bounded.
- **Wire:** one `PROTO_VERSION` bump for the whole plan (Task 1), with a single `SUPPORTED_PROTOS` entry (v1 is a
  private rc: no compatibility machinery). A removed variant renumbers the ones after it (precedent: protocol 26,
  commit `7a436a9c`). No later task changes the client protocol. `KEEPER_PROTO`, `TAKEOVER_PROTO`, the keeper
  protocol's variant order and the takeover protocol's frozen part do not change. The layout format takes one version
  bump (Task 10). The relaunch command line does not change (Task 8 closes windows with `WindowClosed`).
- **Vocabulary:** window, workspace, tab, terminal, session, context (ADR-0006), in code, UI text and docs.
- **Commits:** Conventional Commits scoped by crate (`fix(jetty-server): …`), with `Refs #N`, or `Fixes #N` on the
  task that finishes an issue.
- **Tests are sandboxed:** the `apps/server/tests/support` helpers (temporary `XDG_RUNTIME_DIR` and `XDG_STATE_HOME`,
  `Cleanup`); never the default socket, never the owner's live Jetty, no GUI. End-to-end tests call
  `require_keeper()` and `require_client()` (`apps/server/tests/support/mod.rs`) and build what they name. Stop only
  processes the sandbox started.
- **Docs:** an ADR changed in place per `docs/rules/process/docs-and-rules.md` ("A changed decision revises its ADR in
  place…"): the body rewritten as the current decision, the issue added to the status line's `revised` list, and a
  `## Revisions` entry quoting the replaced text verbatim with its section and one line on why. User guides state the
  current behaviour. No TODOs; deferred work goes to an issue. Never cite a task number of this plan in code or docs.
- **Ledger:** keep a ledger of rulings (deviations from this plan, why, cost if wrong) and report it at the end.

## Review Focus

1. **Keys typed or pasted in an old window in the moment Upgrade… starts, then the upgrade aborts:** each arrives once,
   in order, after the abort; none is lost or doubled. Test: Task 6,
   `keys_sent_before_upgrading_was_read_are_written_once_in_order_after_an_abort`.
2. **A second Upgrade… after an abort:** nothing held during the first handoff is replayed again or carried into the
   second. Test: Task 6, `a_second_handoff_after_an_abort_holds_nothing_from_the_first`.
3. **The layout not kept and the last-focused window gone:** exactly one window still connected reopens on the
   Overview and every other one closes; never none, never two. Test: Task 8,
   `without_the_layout_exactly_one_connected_window_reopens_and_the_rest_close`.
4. **A relaunched window that never comes back** (its `exec` failed): a default attach waits only until the bound,
   then gets the Overview. Test: Task 11, `a_default_attach_waits_at_most_the_reattach_bound_then_gets_the_overview`.
5. **A stop (`SIGTERM`, logout) during a handoff:** no shell starts and ends at once, and no held input is written.
   Test: Task 6, `a_stop_during_a_handoff_starts_no_shell_and_writes_no_held_input`.

## Pre-flight (before Task 1)

Verified at `e880563b`; re-check each before Task 1 and record any that moved in the ledger:

- `Takeover::drops` passes only `Sync` and `Detach` while active (`crates/jetty-server/src/router/takeover.rs`), and
  `Router::handle` drops the rest (`crates/jetty-server/src/router.rs`, `RouterMsg::FromClient(w, m) if …drops`).
- `begin_takeover` order is pause → writer wait → save → `Upgrading` (`crates/jetty-server/src/router/takeover/old.rs`).
- `next_rerun_wake` is not gated on the takeover (`crates/jetty-server/src/router/rerun.rs`); `next_placement` is
  (`router/workspaces.rs`).
- The keeper's `TakeOrphans` arm ends the list whatever `send_copies` returns (`apps/keeper/src/keeper.rs`).
- `EndOlderTerminal` is `ClientMsg` variant 60 and `SetJettyMode` 61 (`crates/jetty-protocol/tests/golden.rs`,
  `older_terminals_are_pinned` and the `PROTO_VERSION 28` pin); `ToKeeper::End` sits before `TakeOverResult`
  (`crates/jetty-protocol/src/keeper.rs`).
- `relaunch_windows` sends `--overview` to every window when `kept_layout` is false, and held attaches are cut at
  `Ready` (`old.rs`, `release_to_new_server`).
- The new build's window attaches `AttachTo::Overview` after `TakeOver::Done` (`crates/jetty-ui/src/app/upgrade/new_window.rs`,
  `upgrade_ran`) and Restart Now… attaches `AttachTo::Default` (`crates/jetty-ui/src/app/connection.rs`, `spawn_restart`).
- `take_text_memfd` leaves the inherited descriptor open without `FD_CLOEXEC` (`crates/jetty-platform/src/unix/memfd.rs`).
- `upgrade::serve` composes (installing the shell integration) before any lock (`apps/server/src/upgrade.rs`);
  `daemon::take_over` returns on `state_dir()?` before printing (`apps/server/src/daemon.rs`).

---

### Task 1: Remove the "Held by an older build" section from the wire, the server and the Overview (#515)

**Files:**
- Modify: `crates/jetty-protocol/src/lib.rs` (`PROTO_VERSION`, version list), `messages/client.rs`
  (`ClientMsg::EndOlderTerminal`), `messages/views.rs` (`OverviewView::older`, `OlderTerminalView`), `messages.rs`,
  `caps/client.rs`, `caps/tests.rs`
- Modify: `crates/jetty-protocol/tests/golden.rs`, `tests/samples/mod.rs`, `tests/external_construction.rs`
- Modify: `crates/jetty-server/src/keeper.rs` (`TerminalKeeper::list_older`, `end_older`, `OlderTerminal`,
  `KeeperEvents::older`), `lib.rs`, `client.rs`, `overview_view.rs`, `router.rs` (`RouterMsg::OlderTerminals`, the
  `older` field), `router/commands.rs`, `router/observers.rs`, `router/overview_actions.rs`, `router/panics.rs`,
  `router/test_support.rs`, `view/decode_tests.rs`
- Delete: `crates/jetty-server/src/router/older.rs`, `crates/jetty-server/src/router/older/tests.rs`
- Modify: `apps/server/src/keeper.rs`, `apps/server/src/keeper/read.rs` (`older_of`), `apps/server/src/keeper/tests.rs`,
  `apps/server/tests/upgrade.rs` (the older-terminals check in `a_relaunch_names_the_workspace_the_window_showed`)
- Modify: `crates/jetty-ui/src/overview/` (`actions.rs`, `card.rs`, `list_state.rs`, `model*`, `row_text.rs`,
  `row_types.rs`, `rows/paint.rs`, `overlay_tests.rs`, `tests.rs`)
- Modify: `crates/jetty-platform/src/unix/procfs.rs` (`command_line`, only if nothing else calls it)
- Modify: `docs/user/workspaces.md` (remove "Terminals held by an older build"), `docs/user/notifications-and-tray.md`
  (remove the "Held by an older build" bullet), `docs/adr/0037-a-keeper-holds-terminals-and-upgrades-hand-them-over.md`

**Interfaces:**
- Consumes: nothing.
- Produces: `PROTO_VERSION` = the value found in Step 1 plus one; `ClientMsg::SetJettyMode` moves to variant 60;
  `OverviewView` without `older`; `TerminalKeeper` and `KeeperEvents` without the older-terminal methods. The
  keeper's `List`/`Held` stay (the new window's End Old Terminals… confirmation uses them, `apps/client/src/upgrade_port.rs`).

- [ ] **Step 1: Find the current protocol version.** Run `grep -n "pub const PROTO_VERSION" crates/jetty-protocol/src/lib.rs`.
  The new value is that plus one; write it as `N+1` below. If `PROTO_VERSION` moved since `e880563b` (28), another
  plan bumped it: take the current value all the same (one bump per plan).

- [ ] **Step 2: Write the failing pins** in `crates/jetty-protocol/tests/golden.rs`: delete `older_terminals_are_pinned`;
  move the `SetJettyMode` pin to variant 60 and the Overview pin to its bytes without the trailing `older` length:

```rust
// PROTO_VERSION N+1: EndOlderTerminal removed; SetJettyMode is ClientMsg variant 60 (0x3c).
assert_bytes(&ClientMsg::SetJettyMode { on: false }, "02 00 00 00 3c 00");
// Tag 0x11, no workspace (len 0), desktop three false bools, truncated false: a body of 6 bytes.
assert_bytes(&ServerMsg::Overview(OverviewView::default()), "06 00 00 00 11 00 00 00 00 00");
```

- [ ] **Step 3: Run them to see them fail.** `cargo test -p jetty-protocol --test golden` — Expected: the two pins FAIL
  (`3d` vs `3c`; one byte too many).

- [ ] **Step 4: Remove the section.** Delete everything Step 6's search names, as `7a436a9c` removed the preview's
  release messages: the variant, the field and its view type, the caps arms, the sample rows (renumbering the
  `ClientMsg` index table from 60 on), the server's arms and `router/older.rs`, the keeper link's `older_of`,
  `list_older`, `end_older` and its `List` asks for the Overview (keep the `List` the link's `finish` asks for), and
  the Overview's `Row::Older`/`Row::OlderHeader` with their menu, card and paint code. Add the version-list line:
  `N+1: the Overview's older-build terminals (`OverviewView::older`, `ClientMsg::EndOlderTerminal`) are removed (#515);
  the variants after it are renumbered one lower.` Remove `ProcFs::command_line` only if
  `git grep -n "command_line" -- crates apps` finds no other caller.

- [ ] **Step 5: Run the tests.** `cargo test -p jetty-protocol && cargo test -p jetty-server && cargo test -p jetty-ui
  && cargo test -p jetty-server-app` — Expected: all pass; name the counts.

- [ ] **Step 6: Prove it is gone.** `git grep -n -E "EndOlderTerminal|OlderTerminal|older_of|list_older|end_older|OlderTerminals|Row::Older|OlderHeader|Held by an older" -- crates apps docs/user`
  — Expected: no output.

- [ ] **Step 7: Docs.** Remove the user-guide text named in Files. Revise ADR-0037 in place: its "Nothing runs unseen"
  first bullet ("The new build's Overview lists the terminals the keeper holds for an older server, …") becomes the
  rule as built: two servers run side by side only during an upgrade, after which every terminal is the surviving
  server's; an old window still open after step 4 warns and confirms closes (the second bullet, kept). Quote the
  replaced bullet in a new `## Revisions` entry (#515; why: the section could not show in normal use, owner ruling on
  #515) and add `revised <date> (#515)` to the status line.

- [ ] **Step 8: Gate and commit.** `scripts/check.sh` (name the counts), then
  `git add <each path changed>` and
  `git commit -m "refactor(jetty-protocol,jetty-server,jetty-ui): remove the Overview's older-build terminals (protocol N+1)" -m "Refs #515"`.

---

### Task 2: Retire the keeper's `End` (#515)

**Files:**
- Modify: `crates/jetty-protocol/src/keeper.rs` (`ToKeeper::End`'s doc only)
- Modify: `apps/keeper/src/keeper.rs` (the `End` arm, `ending`, `is_empty`), `apps/keeper/src/keeper/upgrade.rs`
  (`KILL_WAIT`, `Ending`, `end`, `next_kill`, `kill_due`), `apps/keeper/src/keeper/exits.rs` (`ended_orphans`),
  `apps/keeper/src/table.rs` (`Table::end`), `apps/keeper/src/lib.rs`, `apps/keeper/src/main.rs` (the kill timer)
- Modify: `apps/keeper/src/keeper/tests.rs`, `apps/keeper/src/keeper/tests/takeover.rs`, `apps/keeper/src/table/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`

**Interfaces:**
- Consumes: Task 1 (no server sends `End` any more).
- Produces: a keeper that ignores `ToKeeper::End`; no `KILL_WAIT`.

Ruling: `ToKeeper::End` stays on the wire as a retired slot, its fields unchanged, and `KEEPER_PROTO` stays — why: the
keeper outlives builds and the protocol is append-only (a reader skips what it cannot decode, the lower version is
spoken); removing the variant would make a running older keeper read the next variant, `TakeOverResult`, as `End`,
and a version bump does not stop that (`negotiate` picks the lower) — cost if wrong: one dead variant in the enum.

- [ ] **Step 1: Write the failing test** in `apps/keeper/src/keeper/tests/takeover.rs` (state: a server holding a
  terminal, as `end_signals_then_kills_and_closes_the_copy` builds it):

```rust
#[test]
fn a_retired_end_changes_nothing() {
    // A server holds terminal T (program P). An older build's server sends End for it.
    assert_eq!(rig.msg(&server, ToKeeper::End { server: server.pid, terminal: T }, vec![]), Flow::Go);
    assert!(!program.hung_up(), "no hangup");
    assert!(signals().is_empty(), "no signal");
    // List still shows T, owned by the server.
}
```

- [ ] **Step 2: Run it to see it fail.** `cargo test -p jetty-keeper-app a_retired_end_changes_nothing` — Expected: FAIL
  (the program is hung up).

- [ ] **Step 3: Retire it.** The `End` arm logs at `debug` ("End is retired; ignored") and does nothing. Delete
  `Keeper::end`, `Ending`, `KILL_WAIT`, `next_kill`, `kill_due`, `ended_orphans`, `Table::end`, the main loop's kill
  timer, and the tests of them (`end_signals_then_kills_and_closes_the_copy`, `the_keeper_stays_for_a_kill_due`,
  `an_ended_orphans_exit_is_reported_to_its_owner`); delete any `Hold` method clippy then reports unused. `End`'s doc
  says: retired; no build sends it since #515; a keeper ignores it; the slot stays so later variants keep their index.

- [ ] **Step 4: Run the keeper's tests.** `cargo test -p jetty-keeper-app && cargo test -p jetty-protocol --test keeper`
  — Expected: all pass (the `End` encoding pin in `tests/keeper.rs` unchanged); name the counts.

- [ ] **Step 5: Docs.** Revise ADR-0055 in place: Consequences' "the keeper's pairing, `end_takeover` and `End`" loses
  `End`; "Every bound"'s "Keeper: `KILL_WAIT` 2 s between an ended older terminal's `SIGHUP` and its `SIGKILL`." goes;
  "A cross-build contract" notes that the keeper protocol keeps a retired `End`. Revisions entry (#515), status line.

- [ ] **Step 6: Gate and commit.** `scripts/check.sh`;
  `git commit -m "refactor(jetty-keeper): retire End; the keeper ignores it" -m "Fixes #515"`.

---

### Task 3: A held re-run does not spin the router during an upgrade (#518)

**Files:**
- Modify: `crates/jetty-server/src/router/rerun.rs` (`next_rerun_wake`)
- Test: `crates/jetty-server/src/router/takeover/tests.rs`

**Interfaces:**
- Consumes: nothing.
- Produces: `Router::next_rerun_wake(&self) -> Option<Instant>` returns `None` while `self.takeover.is_active()`.

- [ ] **Step 1: Write the failing test** (state: a pending re-run during a handoff, with the fake clock, as
  `a_rerun_is_not_typed_while_a_handoff_runs` builds it):

```rust
#[test]
fn a_due_rerun_does_not_pull_the_wake_into_the_past_while_a_handoff_runs() {
    // The re-run's wake time has passed; a handoff runs.
    let wake = router.next_wake(far_poll);
    assert!(wake > router.now.at, "the router waits");
    assert_eq!(wake, takeover_deadline.min(far_poll));
    // After the abort the re-run is due again.
    router.abort_takeover("test");
    assert!(router.next_wake(far_poll) <= router.now.at);
}
```

- [ ] **Step 2: Run it to see it fail.** `cargo test -p jetty-server a_due_rerun_does_not_pull_the_wake` — Expected: FAIL.
- [ ] **Step 3: Gate `next_rerun_wake` on `self.takeover.is_active()`,** as `next_placement` is.
- [ ] **Step 4: Run it.** Expected: PASS; `cargo test -p jetty-server` all pass.
- [ ] **Step 5: Gate and commit.** `scripts/check.sh`;
  `git commit -m "fix(jetty-server): a held re-run does not wake the router during an upgrade" -m "Fixes #518"`.

---

### Task 4: After a crash, a terminal the keeper cannot copy is let go, not run unseen (#513)

**Files:**
- Modify: `apps/keeper/src/keeper.rs` (the `ToKeeper::TakeOrphans` arm, `send_copies`), `apps/keeper/src/keeper/upgrade.rs`
  (`take_terminals`'s use of `send_copies`), `apps/keeper/src/main.rs` (the keeper's rules, module doc)
- Test: `apps/keeper/src/keeper/tests.rs`

**Interfaces:**
- Produces: `send_copies<H: Hold>(out: &Outbox, server: u32, taken: Vec<(TerminalId, u32, &H)>) -> Vec<TerminalId>`
  (the terminals whose copies failed; empty: whole). The upgrade path treats non-empty as today's `false`.

Ruling: a terminal whose copies fail on the crash path is closed in the keeper (`Table::close`, dropping what is held,
so its program gets its hangup) and never moved to the new server; its place in the layout restores with a fresh shell,
as after a reboot — why: the server's own failure to adopt an orphan already closes it in the keeper
(`Terminals::adopt`), and nothing would ever show a terminal held for no server (no second `TakeOrphans` comes) —
cost if wrong: a program that a later retry could have saved is hung up; the failure needs the keeper at its
descriptor limit.

- [ ] **Step 1: Write the failing tests** (state: a crashed server with terminals, as
  `a_crashed_server_is_restarted_and_the_next_takes_its_terminal_over` builds it, two terminals, `copies_fail_after(1)`):
  - `a_terminal_whose_copies_fail_after_a_crash_is_let_go_not_moved`: the new server's messages are
    `[Orphan { terminal: T1, .. }, OrphansDone]`; `List` shows T1 owned by the new server and no T2; T2's program
    `hung_up()`; reaping T2's pid later sends no `Exited` to any server.
  - `when_every_copy_fails_the_list_is_empty_and_ended`: `copies_fail_after(0)`: `[OrphansDone]`, the table holds
    nothing, `Flow::Go` (the new server runs).

- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-keeper-app copies_fail` — Expected: FAIL (T2 is still held).
- [ ] **Step 3: Implement** the ruling in the `TakeOrphans` arm.
- [ ] **Step 4: Run the keeper's tests,** including `a_failed_copy_leaves_the_list_unended_and_the_abort_gives_the_terminals_back`
  (unchanged). Expected: all pass.
- [ ] **Step 5: Docs.** The keeper's rules in `apps/keeper/src/main.rs` gain the rule (ADR-0050 points there).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(jetty-keeper): after a crash, let go of a terminal whose descriptors cannot be copied" -m "Fixes #513"`.

---

### Task 5: The old server's handoff start: `Upgrading` first, writers drained before the pause (#510)

**Files:**
- Modify: `crates/jetty-server/src/router/takeover/old.rs` (`begin_takeover`, `wait_for_writers`),
  `crates/jetty-server/src/router/takeover.rs` (module doc), `crates/jetty-server/src/router/input.rs`
  (`release_lost_presses`), `crates/jetty-server/src/router.rs` (its call in the turn)
- Test: `crates/jetty-server/tests/upgrade.rs`, `crates/jetty-server/src/router/takeover/tests.rs`,
  `crates/jetty-server/src/router/input/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`, `docs/user/workspaces.md` ("What Upgrade… does")

**Interfaces:**
- Produces: `fn wait_for_writers(&self, deadline: Instant) -> Result<(), String>` (one deadline for both waits).

`begin_takeover`'s order becomes: the checks (codec, descriptors) → a pending re-run refuses → every window told
`Upgrading` → lost presses released (`release_lost_presses`) → writers drained → readers paused → writers drained
again (answers a reader queued while parking) → the save and the thread, as today. The two writer waits share one
`PAUSE_WAIT` deadline, so the turn still blocks at most `2 × PAUSE_WAIT`.

Ruling: a re-run pending when the keeper asks refuses the upgrade before `Upgrading` ("terminal N has a command still
to type; try again in a moment"), as input a program has not read does — why: the old server exits on success without
carrying it, and carrying it needs the versioned state part (a `TAKEOVER_PROTO` bump, so every upgrade between builds
would fall to step 3); a re-run waits at most `rerun_prompt` (5 s) plus `editor_fallback` — cost if wrong: Upgrade…
fails in the seconds after a Reopen with re-run, and a retry works.

Ruling: `release_lost_presses` does nothing while a handoff runs; a press lost during it is released after an abort and
never after a success — why: a release written after the writer wait could sit in a writer when the old server exits;
releases owed when the handoff begins are written before the wait — cost if wrong: a program may see a press without
its release when a window closes mid-press during a successful upgrade, as when a window is relaunched mid-press.

Ruling: the router staying blocked up to `2 × PAUSE_WAIT` in one turn is not changed — why: with `Upgrading` sent first
every window shows the overlay during that turn, so the block delays only what no window shows — stays on #510.

- [ ] **Step 1: Write the failing tests.**
  - `crates/jetty-server/tests/upgrade.rs`, `a_window_hears_upgrading_before_a_terminal_fails_to_pause` (state: a
    terminal that does not pause, as `a_terminal_that_does_not_pause_aborts_and_resumes_the_rest` builds it): the
    window reads `Upgrading`, then `UpgradeAborted` naming the terminal.
  - `the_writers_drain_before_the_readers_pause` (state: a scripted terminal whose `input_waiting()` is true while it
    is paused and false a few polls after a resume, standing for readline blocked on its echo; build it beside the
    writer-waiting terminal of `input_a_program_has_not_read_aborts_the_upgrade_and_is_kept`): the upgrade is not
    aborted (the state part is sent).
  - `input_never_read_still_aborts_within_one_writer_bound`: a terminal whose input never drains aborts, and
    `begin_takeover` returns in under `2 × PAUSE_WAIT` plus 500 ms.
  - `router/takeover/tests.rs`, `a_pending_rerun_refuses_the_upgrade` (state: as
    `a_rerun_is_not_typed_while_a_handoff_runs`): windows get `UpgradeAborted` whose text names the terminal and never
    `Upgrading`; no terminal is paused; the channel is shut down.
  - `router/input/tests.rs`, `a_lost_press_waits_out_a_handoff_and_is_released_after_an_abort` (state: as
    `a_held_press_is_released_when_its_windows_connection_drops`, with a handoff begun first): no release is written
    while it runs; after the abort it is written once.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-server <name>` for each new test — Expected: FAIL.
- [ ] **Step 3: Reorder `begin_takeover`** as above and gate `release_lost_presses` on `!self.takeover.is_active()`.
- [ ] **Step 4: Run the tests.** `cargo test -p jetty-server` — Expected: all pass, the existing upgrade tests included.
- [ ] **Step 5: Docs.** ADR-0055 ("How the servers meet", the input bullet; "Every bound", the old server's pause
  waits) and the user guide's "What Upgrade… does" (the pending re-run case under "When the upgrade can't bring
  everything"). Revisions entry (#510).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(jetty-server): an upgrade tells the windows first and drains the writers before pausing" -m "Refs #510"`.

---

### Task 6: The old server holds what arrives during a handoff and replays it after an abort (#510)

**Files:**
- Modify: `crates/jetty-server/src/router/takeover.rs` (`Takeover`: `drops` becomes the hold), `takeover/old.rs`
  (`abort_takeover`, `release_to_new_server`, a stop's abort), `crates/jetty-server/src/router.rs` (`handle`,
  `Wake::Shutdown`)
- Test: `crates/jetty-server/tests/upgrade.rs`, `crates/jetty-server/src/router/takeover/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`, `docs/user/workspaces.md`

**Interfaces:**
- Consumes: Task 5's order.
- Produces (crate-private, `router::takeover`):
  - `const HELD_COMMANDS: usize = 64;` and text held per window at most `jetty_protocol::MAX_PASTE` bytes
  - `Takeover::holds(&self, w: WindowId, msg: &ClientMsg) -> bool` (replaces `drops`)
  - `Takeover::hold(&mut self, w: WindowId, msg: ClientMsg)`; `Takeover::forget_window(&mut self, w: WindowId)`
  - `Takeover::defer_exit(&mut self, t: TerminalId, code: <RouterMsg::TermExited's code type>)`
  - `Router::abort_takeover_for_stop(&mut self, why: &str)`

The rules, while the old side runs a handoff (`Paused` or `AwaitingReady`; not as an upgrade's new server):
- A window's command is held in arrival order instead of dropped; past `HELD_COMMANDS` or `MAX_PASTE` bytes of
  `Text`/`Paste`/`PasteRaw` for that window, later ones are dropped as today, logged once per window.
- `Sync` is answered at once only when nothing of that window is held; otherwise it is held behind them. `Detach`
  passes, and a window that detaches or whose connection ends takes its held commands with it.
- `RouterMsg::TermExited` is deferred: no keeper `Close`, no Recently closed entry, no shell kept open, so the list of
  terminals the new server takes stays whole. With exits deferred and commands held, nothing asks for a shell during
  the handoff (`keep_workspace_open` runs only from an exit) and nothing queues a Recently closed save, so none can be
  written after `Released`; the refusal of a spawn in `Router::apply` stays as a guard.
- **Abort:** the readers resume and the saver goes on (as today), then the deferred exits are applied, then the held
  commands in arrival order, then the windows are told `UpgradeAborted`, then the waiting attaches and placements.
- **Success (`Ready`):** held commands and deferred exits are dropped; the windows relaunch, and the new server closes a
  program the old one reaped, from its pidfd (ADR-0055).
- **Stop during the handoff:** `abort_takeover_for_stop`: the channel is shut down, the readers resume, the saver goes
  on, the deferred exits are applied, and the held commands, waiting attaches and placements are dropped; then
  `end_for_restart` as today.

Ruling: hold everything `drops` drops today and replay it all — why: what the user did before the overlay appeared is
what a served window would have done; one rule for input, queries, sizes, focus reports and seen marks — cost if
wrong: a layout command made in that instant (a new tab, a close) runs a few seconds late after an abort.

Ruling: the bound is 64 commands and `MAX_PASTE` bytes per window, dropping beyond it — why: the window covers itself
within a frame of reading `Upgrading`, so the gap holds a handful of commands or one paste; dropping is today's
behaviour — cost if wrong: a window that sends more in the gap loses the rest after an abort.

- [ ] **Step 1: Write the failing tests** in `crates/jetty-server/tests/upgrade.rs` (state: a handoff begun with a
  scripted peer, as `a_takeover_request_pauses_terminals_and_tells_windows` builds it; the abort as
  `abort_resumes_terminals_and_tells_windows`; success as `ready_relaunches_every_window_then_releases_and_exits_without_saving`):

```rust
#[test]
fn keys_sent_before_upgrading_was_read_are_written_once_in_order_after_an_abort() {
    // During the handoff the window sends Text "ab", Text "c", Key Enter, then Sync { id: 7 }.
    // Before the abort: no Synced, and the terminal's input is empty. After the peer aborts:
    assert_eq!(terminal_input(t), b"abc\r");
    // Synced { id: 7 } comes only after those writes, and nothing is written twice.
}
```

  - `a_query_held_during_a_handoff_is_answered_after_an_abort`: a `Search` sent during it gets its `SearchResult`
    after the abort.
  - `a_resize_held_during_a_handoff_applies_after_an_abort`: the terminal's size after the abort is the held one.
  - `held_commands_go_when_the_upgrade_succeeds`: `Text` during it; after `Ready` the window reads `Relaunch` and the
    terminal's input is empty.
  - `a_window_that_leaves_takes_its_held_commands_with_it`: `Text`, then `Detach`, then the abort: nothing written.
  - `held_commands_past_the_bound_are_dropped`: 65 `Text` commands of one byte: after the abort the first 64 bytes.
  - `a_second_handoff_after_an_abort_holds_nothing_from_the_first` (Review Focus 2): hold a `Text`, abort, begin a
    second handoff, abort it: the byte is written once in all.
  - `a_program_that_exits_during_a_handoff_stays_listed_until_it_ends`: the workspace's only terminal; its
    `TermExited` during it sends the keeper no `Close` and the spawner starts nothing; after the abort the keeper gets
    `Close` and Recently closed lists it.
  - `nothing_is_saved_while_a_handoff_runs`: an exit and a held `CloseTab` during it: the session store sees no save
    until the abort.
  - `a_stop_during_a_handoff_starts_no_shell_and_writes_no_held_input` (Review Focus 5): a held `NewTab`, a held `Text`
    and a waiting placement, then `SIGTERM`: the spawner starts nothing, the terminal's input is empty, and the server
    ends as a stop does.
  - In `router/takeover/tests.rs`, `only_sync_and_detach_pass_while_a_handoff_runs` becomes
    `sync_waits_behind_held_commands_and_detach_passes`.

- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-server --test upgrade` — Expected: the new tests FAIL.
- [ ] **Step 3: Implement** the rules above.
- [ ] **Step 4: Run the tests.** `cargo test -p jetty-server` — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055: the input bullet ("input that reaches the old server once it has begun is dropped,
  even if the upgrade aborts" becomes: held, replayed after an abort, dropped on success); the state-part bullets on
  the pause; user guide "What Upgrade… does" ("as do keys typed in the moment before the overlay appears, even if the
  upgrade then stops"). Revisions entry (#510).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(jetty-server): an upgrade holds what arrives during it and replays it after an abort" -m "Refs #510"`.

---

### Task 7: The window under the overlay, and a connection cut before `Welcome` (#510, #519, #512)

**Files:**
- Modify: `crates/jetty-ui/src/app/session.rs` (`send_seen`), `crates/jetty-ui/src/app/focus_report.rs`,
  `crates/jetty-ui/src/app/raise.rs` (`report_window_focus`), `crates/jetty-ui/src/app/connection.rs`,
  `crates/jetty-ui/src/app/new.rs` (the first start)
- Test: `crates/jetty-ui/src/app/upgrade/tests.rs`, `crates/jetty-ui/src/app/new.rs` tests

**Interfaces:**
- Produces: `pub(crate) fn first_start(relaunched: bool) -> ServerStart` (`crates/jetty-ui/src/app/new.rs`).

The rules:
- While `upgrade.holds_input()`, the window takes no seen mark, focus report or window-focus report as sent (it skips
  the bookkeeping, as `pane_widgets` skips a resize), so the first frame after `UpgradeAborted` sends the current
  state. The server holds what was sent before the overlay (Task 6).
- A connection that ends before its `Welcome` (no protocol negotiated) is tried again once, at once, with
  `ServerStart::Never`; a second such end shows the banner as today. A connection that ends after `Welcome` is
  unchanged.

Ruling: a connection cut before `Welcome` waits for a server instead of starting one — why: a server accepted it a
moment ago, and the cuts that happen before `Welcome` are an old server letting go (its handshakes stop once welcoming
closes, and `wake_accept` can take one queued connection), where a start races the new server's bind at step 3 — cost
if wrong: a window that meets a server dying on its own waits up to `AWAIT_SERVER` (20 s) before its banner.

- [ ] **Step 1: Write the failing tests** (state: a window that got `Upgrading` and then `UpgradeAborted`, and the
  connect recorder the upgrade tests assert `(AttachTo, ServerStart)` pairs with):
  - `seen_marks_and_focus_reports_under_the_overlay_go_out_after_an_abort`: focus moves and a terminal's status changes
    under the overlay: nothing sent; the first frame after `UpgradeAborted` sends `WindowFocused`, `FocusReport` and
    `MarkSeen` for the current state; with `Relaunch` instead of the abort, none is ever sent.
  - `a_connection_that_ends_before_welcome_is_tried_again_without_starting_a_server`: the recorder sees
    `[(attach, IfNoneAnswers), (attach, Never)]`; a second end before `Welcome` adds nothing and the banner shows.
  - `a_connection_that_ends_after_welcome_is_not_tried_again`.
  - `first_start_never_starts_a_server_for_a_relaunched_window`: `first_start(true) == ServerStart::Never`,
    `first_start(false) == ServerStart::IfNoneAnswers`.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-ui upgrade::tests` — Expected: FAIL (and
  `first_start` does not compile).
- [ ] **Step 3: Implement** the rules; extract `first_start` from `ClientApp::new`.
- [ ] **Step 4: Run** `cargo test -p jetty-ui` — Expected: all pass.
- [ ] **Step 5: Gate and commit.** `git commit -m "fix(jetty-ui): the overlay keeps focus and seen marks for after an abort; a cut handshake waits for a server" -m "Refs #510 #519 #512"`.

---

### Task 8: Who gets which `Relaunch`: held windows too, and one survivor without the layout (#510, #516)

**Files:**
- Modify: `crates/jetty-server/src/router/takeover/old.rs` (`release_to_new_server`, `relaunch_windows`)
- Test: `crates/jetty-server/tests/upgrade.rs`; the old window's handling of `WindowClosed` under the overlay in
  `crates/jetty-ui/src/app/upgrade` tests (find where `ServerMsg::WindowClosed` is handled: `app/session.rs`)
- Modify: `docs/adr/0055-the-upgrade-as-built.md`, `docs/user/workspaces.md`

**Interfaces:**
- Produces: no new type; the rules below.

The rules at `Ready`:
- **Layout kept:** a window showing a workspace gets `--attach-workspace <id>`, one without `--overview` (today). A
  window that attached during the handoff (held in `takeover.waiting`) is relaunched too, not cut: with
  `--attach-workspace <id>` when its attach named workspace `id`, else `--overview`. A held tray link is cut as today.
- **Layout not kept:** exactly one window gets `--overview`; every other window (and held window) is sent
  `ServerMsg::WindowClosed` and no `Relaunch`. The survivor is, among the windows
  and held windows still connected, the one `Connections::last_focused_window` names, else the lowest window id.
- An old window that reads `WindowClosed` under the upgrade overlay closes and exits: it starts no server, flushes
  no queued launch, asks no confirmation and carries no text. Step 1 checks what `WindowClosed` does today under the
  overlay (`app/session.rs`, `windows.rs`'s `flush_on_exit`) and Step 3 makes it so if it does not.

Ruling: the survivor is the most recently focused window, else the oldest — why: it is where the user was, and its
relaunch takes the activation token so it comes back in front — cost if wrong: the Overview reopens on another monitor
or workspace of the desktop than the user expects.

Ruling (session, on the owner's #516.3 ruling "one reopens on the Overview, the others close"): the others are closed
with `WindowClosed`, not relaunched with a new `--close` argument — why: the old server and its windows are the same
build, so the close depends on no cross-build contract, and no window execs a new binary only to exit — cost if wrong:
none known; text copied last in a window that closes is lost from the clipboard either way (the survivor carries its
own).

- [ ] **Step 1: Write the failing tests** (state: the scripted-peer handoff of `ready_relaunches_every_window_then_releases_and_exits_without_saving`;
  a held window as `a_window_that_attaches_during_an_upgrade_waits_for_its_end`):
  - `a_window_that_attached_during_the_upgrade_is_relaunched_too`: kept layout; a held `Workspace(id)` attach reads
    `Relaunch` with `["--attach-workspace", id]`, a held `Default` attach `["--overview"]`; a held tray link reads
    end-of-file and no `Relaunch`.
  - `without_the_layout_exactly_one_connected_window_reopens_and_the_rest_close` (Review Focus 3): three windows; the
    second reports focus last, then detaches during the handoff; `kept_layout: false`: exactly one of the other two
    reads `--overview` (the more recently focused) and the other reads `WindowClosed` and no `Relaunch`; with no focus ever reported, the lowest
    window id survives; with only a held window, it survives.
  - `an_old_window_told_window_closed_under_the_overlay_exits_without_a_launch_or_a_server` (jetty-ui, the upgrade
    model's test app with the overlay up): after `WindowClosed` the window asks to close, no `OpenWindow` call is
    made and no server start is requested.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL (compile errors for the new names first).
- [ ] **Step 3: Implement** the rules.
- [ ] **Step 4: Run** `cargo test -p jetty-server && cargo test -p jetty-ui`
  — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055: "A relaunch names the workspace alone" (`--overview` for every window when the layout
  was not kept → one survivor, the rest closed with `WindowClosed`; held windows relaunched). User guide: "The layout can't be read … every old window reopens on the Overview".
  Revisions entry (#510, #516).
- [ ] **Step 6: Gate and commit.** `git commit -m "feat(jetty-server,jetty-ui): relaunch held windows; without the layout one window reopens and the rest close" -m "Refs #510 #516"`.

---

### Task 9: The step-3 start race, end to end, with a window attaching during it (#519, #512)

**Files:**
- Modify: `crates/jetty-server/src/upgrade.rs` (`Upgrade::speaks`), `crates/jetty-server/src/router/takeover/incoming.rs`
  (`Hello` and the `Welcome` check use it), `crates/jetty-server/src/config.rs` (`ServerConfig::takeover_hold`),
  `crates/jetty-server/src/router/takeover/peer.rs` (calls the hold after `Hello`)
- Modify: `apps/server/src/takeover_faults.rs`, `apps/server/src/upgrade.rs`, `apps/server/src/main.rs`
- Test: `apps/server/tests/upgrade.rs`, `apps/server/tests/support/upgrade.rs`

**Interfaces:**
- Consumes: Task 7 (a relaunched window starts no server), Task 8 (held windows are relaunched).
- Produces: `Upgrade::speaks: u32` (the takeover version this new server says in `Hello` and expects in `Welcome`;
  `TAKEOVER_PROTO` in a shipped build); `ServerConfig::takeover_hold: Option<Arc<dyn Fn() + Send + Sync>>`, called
  on the old server's takeover thread after `Hello`, before the state part or `Refused`; in `takeover_faults`:
  `PROTO_VAR = "JETTY_TAKEOVER_PROTO"`, `HOLD_VAR = "JETTY_TAKEOVER_HOLD"`, `fn speaks() -> u32`,
  `fn hold() -> Option<Arc<dyn Fn() + Send + Sync>>` (waits until the file `HOLD_VAR` names exists, at most
  `TAKEOVER_STATE_WAIT`).

Ruling: the different-`TAKEOVER_PROTO` end-to-end test is done here (the checklist's third item) — why: `speaks` is one
field and one override under `takeover-faults`, and the step-3 test needs it anyway — cost: none in a shipped build.
The state part's negotiation stays on #519 (owner ruling).

- [ ] **Step 1: Write the failing tests** in `apps/server/tests/upgrade.rs` (state: `old_server()` with a counting
  shell and window A; the hold variable set on the old server's start, its file absent):
  - `a_step_3_upgrade_keeps_every_program_and_a_window_attaching_meanwhile_starts_no_server`: run the starter with
    `JETTY_TAKEOVER_PROTO` = `TAKEOVER_PROTO + 1`; once A reads `Upgrading`, window B attaches `Default` (held); create
    the hold file; A and B read `Relaunch` (B: `["--overview"]`); B's stand-in connects at once, retrying without
    starting a server (as `ServerStart::Never` does) for up to `AWAIT_SERVER`, so it meets the gap where nothing
    listens; it reaches a server whose pid is not the old one; the keeper lists exactly one server, with a takeover
    version; the shell's pid is alive and keeps counting in the new server's terminal (screen blank before the new
    output: step 3).
  - `output_written_while_the_readers_are_paused_arrives_once` (#512): with the hold, after A reads `Upgrading`,
    `write_as_output_of(pid, "marker-…")`; create the hold file; after the relaunch, the new server's screen shows the
    marker exactly once.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-server-app --test upgrade step_3` — Expected: FAIL
  (the override does not exist; the window is cut, not relaunched, before Task 8).
- [ ] **Step 3: Implement** `speaks`, the hold and their `takeover_faults` overrides.
- [ ] **Step 4: Run** `cargo test -p jetty-server-app --test upgrade` — Expected: all pass; run it three times, as the
  test exercises a timing gap.
- [ ] **Step 5: Gate and commit.** `git commit -m "test(apps/server): the step-3 upgrade end to end, with a window attaching during it" -m "Refs #519 #512"`.

---

### Task 10: The layout records which workspaces a window showed (#516)

**Files:**
- Modify: `crates/jetty-core/src/saved.rs` (`SavedWorkspace::shown`), `crates/jetty-core/src/lifecycle/restore.rs`
  (`saved_layout`)
- Modify: `crates/jetty-persist/src/layouts.rs` (format version, migration)
- Modify: every `SavedWorkspace { … }` literal: `git grep -n "SavedWorkspace {" -- crates apps`
- Test: `crates/jetty-core/src/lifecycle/restore/tests.rs`, `crates/jetty-persist/src/layouts/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md` (Consequences: the layout version), ADR-0034's format line

**Interfaces:**
- Produces: `SavedWorkspace::shown: bool` — a window showed it when the layout was saved; `false` in a layout from an
  older version. The layout format version: the value `grep -n "const VERSION" crates/jetty-persist/src/layouts.rs`
  shows (3 at `e880563b`) plus one.

Ruling: carry "shown" in the layout, not the takeover protocol — why: the layout format is versioned with migrations
and a newer server reads an older one, while a new message in the state part needs a `TAKEOVER_PROTO` bump (every
upgrade between builds would fall to step 3) — cost if wrong: the first upgrade from a build before this one holds no
attach (as today).

- [ ] **Step 1: Write the failing tests:** `saved_layout_marks_the_workspaces_a_window_shows` (from the state of
  `saved_layout_lists_detached_workspaces_first_and_keeps_the_tree`: the shown one `true`, the detached ones `false`);
  `a_previous_version_layout_migrates_with_nothing_shown`; `shown_round_trips`.
- [ ] **Step 2: Run them to see them fail.** Expected: compile failure on `shown`.
- [ ] **Step 3: Implement** the field, the version bump and its migrate step.
- [ ] **Step 4: Run** `cargo test --workspace` — Expected: all pass.
- [ ] **Step 5: Docs and commit.** ADR-0055 Consequences ("`layouts.json` is at version 3 …") and ADR-0034's format
  line, revised in place (#516).
  `git commit -m "feat(jetty-core,jetty-persist): the saved layout records which workspaces a window showed" -m "Refs #516"`.

---

### Task 11: After an upgrade, a default attach waits for the relaunched windows (#516)

**Files:**
- Modify: `crates/jetty-server/src/intervals.rs` (`reattach_wait`, `REATTACH_WAIT`), `crates/jetty-server/src/router.rs`
  (`attach`, `next_wake`, the turn), `crates/jetty-server/src/router/takeover/new.rs` (`restore_taken`,
  `take_over_listening`)
- Create: `crates/jetty-server/src/router/reattach.rs`
- Test: `crates/jetty-server/tests/upgrade_new.rs`, `crates/jetty-server/src/intervals.rs` tests

**Interfaces:**
- Consumes: `SavedWorkspace::shown` (Task 10).
- Produces: `pub const REATTACH_WAIT: Duration = Duration::from_secs(30);`, `Intervals::reattach_wait`; a router
  `Reattach { awaiting: BTreeSet<WorkspaceId>, until: Instant, held: Vec<ClientLink> }`.

The rules (the new server, after a takeover that kept the layout):
- `awaiting` = the restored workspaces that were `shown` and kept their id; `until` = the moment listening starts plus
  `reattach_wait`.
- An attach naming an awaiting workspace runs at once and ends its wait. A `Default` attach (or a `Handoff` turned
  into one) waits while any workspace awaits and the bound has not passed; `NewWorkspace`, `Overview` and `Tray`
  attaches never wait.
- When the last awaiting workspace is attached, the waiting attaches run in arrival order. At `until`, each waiting
  attach is attached as an Overview window (an observer) and sent `ServerMsg::OverviewRequest(OverviewRequest::Show)`.
  A waiting window that goes is dropped. `next_wake` includes `until`.
- Nothing waits after a plain start, a crash restore, step 2, or a step-3 restore of a layout without `shown`.

Ruling: `REATTACH_WAIT` is 30 s, `UPGRADING_WAIT` — why: a relaunched window gives its relaunch up `UPGRADING_WAIT`
after it handed it to its worker, which is after its `Relaunch` and so before the new server listens; past it every
window has `exec`'d or given up — cost if wrong: when a relaunch failed, a plain `jetty` started meanwhile waits 30 s
and gets the Overview; a window `exec`'d in the last instant may find its workspace taken.

Ruling: only a request that can take a returning window's workspace waits (`Default`) — why: nothing else can take one,
so waiting would only delay — cost if wrong: none observable.

- [ ] **Step 1: Write the failing tests** in `crates/jetty-server/tests/upgrade_new.rs` (state: a step-1 takeover as
  `step_1_restores_the_layout_with_screens_and_keeps_ids` builds it, with a layout of workspaces 1 and 2 `shown` and 3
  not, and `window_on`):
  - `a_default_attach_waits_for_the_relaunched_windows_then_runs`: a `Default` attach right after listening gets no
    view; a window on 1 attaches: still none; a window on 2 attaches: the `Default` window shows workspace 3.
  - `a_default_attach_waits_at_most_the_reattach_bound_then_gets_the_overview` (Review Focus 4): `reattach_wait`
    300 ms, workspace 2's window never comes: no view before 300 ms; then `OverviewRequest(Show)` and no workspace;
    workspace 2 still detached.
  - `a_new_workspace_attach_never_waits`; `without_the_layout_kept_nothing_waits` (step 2);
    `a_plain_start_holds_no_attach` (a plain start restoring a layout with `shown` workspaces).
  - `intervals.rs`: the defaults test gains `reattach_wait == Duration::from_secs(30)`.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the rules in `router/reattach.rs`.
- [ ] **Step 4: Run** `cargo test -p jetty-server` — Expected: all pass.
- [ ] **Step 5: Gate and commit.** `git commit -m "feat(jetty-server): after an upgrade, a default attach waits for the relaunched windows" -m "Refs #516"`.

---

### Task 12: The window that ran Upgrade… or Restart Now… re-runs its launch request (#516)

**Files:**
- Modify: `crates/jetty-ui/src/app.rs` (`ClientApp` keeps the request), `crates/jetty-ui/src/app/new.rs`,
  `crates/jetty-ui/src/app/upgrade/new_window.rs` (`upgrade_ran`), `crates/jetty-ui/src/app/connection.rs`
  (`reconnect_to`, `spawn_restart`), `crates/jetty-ui/src/upgrade.rs` (module doc)
- Test: `crates/jetty-ui/src/app/upgrade/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`, `docs/user/workspaces.md`

**Interfaces:**
- Consumes: Task 11 (the server holds a `Default` attach).
- Produces: `pub(crate) struct LaunchRequest { attach: AttachTo, launch: Option<LaunchSpec>, overview: Option<OverviewRequest> }`
  built in `ClientApp::new` from `AppOptions::attach`, the first launch and `AppOptions::overview`;
  `ClientApp::launch_request: Option<LaunchRequest>`, taken by the first reconnect after `TakeOver::Done` or by Restart
  Now…'s connect.

The rules: after `TakeOver::Done` the window connects with its launch request and `ServerStart::Never` (the server
holds a `Default` one, Task 11); Restart Now… (and End Old Terminals…) connects with it and
`ServerStart::IfNoneAnswers`. The request is used once; later reconnects attach `Default` as today. After
`TakeOver::Failed` the window reconnects as today.

- [ ] **Step 1: Write the failing tests** (state: the upgrade tests' new-build window with its connect recorder; the
  existing assertion of `[(AttachTo::Overview, ServerStart::Never)]` after `Done` changes):
  - `after_an_upgrade_the_window_asks_for_what_it_was_launched_for`: launched with `NewWorkspace` and profile X → the
    recorder sees `NewWorkspace` with profile X's launch and `Never`; launched plain → `(Default, Never)`; launched
    `--overview` → `(Overview, Never)` and the Overview opens.
  - `restart_now_asks_for_what_the_window_was_launched_for` (`IfNoneAnswers`).
  - `the_launch_request_runs_once`: a later banner Restart attaches `Default`.
  - `a_window_told_to_show_the_overview_after_an_upgrade_shows_it`: a window that asked `Default` and is attached as an
    observer and sent `OverviewRequest(Show)` shows the Overview (Task 11's fallback).
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the rules.
- [ ] **Step 4: Run** `cargo test -p jetty-ui` — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055: "The window that chose Upgrade… attaches the Overview, since a default attach could
  take a workspace a relaunched window is returning to." becomes the rule as built (the layout's `shown`, the new
  server's wait for a default attach, the window's re-run of its request), with `REATTACH_WAIT` added to "Every
  bound"; the Busy answer's manual Try Again recorded as decided, with "Retrying a busy upgrade by itself"
  under Alternatives considered (owner ruling on #516: the user decides when; a retry needs a poll or a keeper message
  and upgrades later without a fresh click). User guide: "the window where you chose Upgrade… opens the Overview".
  Revisions entry (#516).
- [ ] **Step 6: Gate and commit.** `git commit -m "feat(jetty-ui): after Upgrade… or Restart Now…, the window opens what it was launched for" -m "Fixes #516"`.

---

### Task 13: The keeper bounds a takeover and keys it right (#520, #512)

**Files:**
- Modify: `apps/keeper/src/table.rs` (`Takeover` keeps the old server's start sequence; `cancel_takeover`),
  `apps/keeper/src/keeper/upgrade.rs` (`take_over`), `apps/keeper/src/keeper.rs` (the takeover deadline, the pair
  seam), `apps/keeper/src/os.rs` and the `Processes` trait (`kill`), `apps/keeper/src/main.rs` (the loop's wake)
- Test: `apps/keeper/src/keeper/tests/takeover.rs`, `apps/keeper/src/table/tests.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`

**Interfaces:**
- Produces: `pub const TAKEOVER_BOUND: Duration = Duration::from_secs(60);`; `Table::cancel_takeover(&mut self)`
  (forgets the pairing, retires nobody, moves nothing); `Processes::kill(&mut self, pid: u32) -> io::Result<()>`;
  `Keeper::next_takeover_deadline(&self) -> Option<Instant>`; a `pair: fn() -> io::Result<(SeqStream, SeqStream)>`
  field (default `jetty_platform::seq_pair`), set by tests.

The rules:
- A takeover not ended within `TAKEOVER_BOUND` of its `TakeOver` fails: `end_takeover(false)`, the starter is told
  (`TakeOverDone { ok: false }`), and the new server is sent `SIGKILL` (it outlived every bound of its own); its exit is
  then handled as any failed new server's.
- A `TakeOver` from the takeover's own new server is ignored (logged), not answered `Busy`.
- `end_takeover(false)` gives the moved terminals back only to the same old server: the pid and its start sequence
  (`Server::seq`) both match.
- `NOT_CONNECTED` and a failed `seq_pair` call `cancel_takeover`, not `end_takeover(false)`.

Ruling: `TAKEOVER_BOUND` is 60 s, the starter's `TAKE_OVER_WAIT` — why: past the new server's own bounds from
`TakeOver` to listening (10 + 10 + 5 + 10 + 2 s, ADR-0055), and the starter has reported a failure by then — cost if
wrong: a new server slowed past 60 s (a hung disk) is killed; its terminals are recovered as after a crash.

Ruling: identify the old server by its start sequence, not by its connection — why: the table holds no connections and
a sequence never repeats in a keeper's life — cost: none.

Ruling: no "take failed" keeper message, so a copy failure still aborts only after `ORPHANS_WAIT` (2 s) — why: a new
keeper message and protocol version to save 2 s in a failure that needs the keeper at its descriptor limit — stays on
#520.

- [ ] **Step 1: Write the failing tests** (state: `paired()` in `tests/takeover.rs`):
  - `a_takeover_past_its_bound_fails_and_the_new_server_is_killed`: at `TAKEOVER_BOUND - 1 ms` nothing; at the bound
    the starter gets `TakeOverDone { ok: false, .. }`, the fake `Processes` saw `kill(new)`, and a later `TakeOver`
    from a third server is not `Busy`.
  - `a_repeated_take_over_from_the_upgrades_new_server_is_ignored`: neither it nor its starter gets `Busy`; the
    pairing is unchanged.
  - `table/tests.rs`, `a_failed_takeover_gives_nothing_to_a_server_that_reused_the_old_pid`: the old server exits, a
    server started next gets the same pid; `end_takeover(false)` leaves the terminals with the new server.
  - `an_old_server_not_connected_cancels_the_takeover_and_retires_nobody` and
    `no_channel_for_the_upgrade_cancels_it_and_retires_nobody` (the `pair` seam fails): `ListServers` still lists both
    with their takeover versions; a later `TakeOver` pairs.
- [ ] **Step 2: Run them to see them fail.** `cargo test -p jetty-keeper-app takeover` — Expected: FAIL.
- [ ] **Step 3: Implement** the rules.
- [ ] **Step 4: Run** `cargo test -p jetty-keeper-app` — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055 "Every bound" gains "Keeper: `TAKEOVER_BOUND` 60 s …"; revisions entry (#520).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(jetty-keeper): bound a takeover, ignore its own repeat, key it by start" -m "Refs #520 #512"`.

---

### Task 14: A bounded hook-socket release; the carried text's descriptor is close-on-exec (#520)

**Files:**
- Modify: `crates/jetty-agents/src/hook_listener.rs` (`release`)
- Modify: `crates/jetty-platform/src/unix/memfd.rs` (`take_text_memfd`)

**Interfaces:**
- Produces: `const HOOK_STOP_WAIT: Duration = Duration::from_secs(1);` in `hook_listener.rs`.

Ruling: `release` waits for its accept thread with its own `recv_timeout` on an "ended" channel, as
`jetty-server`'s `join_within` does, rather than moving `join_within` to a shared crate — why: `jetty-platform` has no
`crossbeam-channel`, and a shared helper for one caller adds a dependency edge — cost: two copies of a ten-line wait.
On timeout the listener is kept open (as `Listening::release` keeps it) and `None` is returned.

Ruling: mark the inherited descriptor close-on-exec (a borrowed fd, `#[allow(unsafe_code)]` with `// SAFETY:`) rather
than close it — why: the number came from `--clipboard-fd`, and closing it would free a number other code may reuse
while the args still name it — cost: one empty descriptor open until the window exits.

- [ ] **Step 1: Write the failing tests.**
  - `hook_listener.rs`: `a_release_whose_accept_thread_does_not_end_returns_within_its_bound`. First find how to keep
    the accept thread busy: if it serves a connection itself, hold one open without sending; otherwise add a
    test-only hook the thread waits on. Assert `release` returns within `HOOK_STOP_WAIT` + 500 ms and the socket file
    still exists.
  - `memfd.rs`: `the_inherited_descriptor_is_close_on_exec_once_read`: after `take_text_memfd(fd, …)`,
    `rustix::io::fcntl_getfd` on `fd` has `FdFlags::CLOEXEC`.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p jetty-agents && cargo test -p jetty-platform` — Expected: all pass.
- [ ] **Step 5: Gate and commit.** `git commit -m "fix(jetty-agents,jetty-platform): bound the hook socket's release; the carried text's descriptor is close-on-exec" -m "Refs #520"`.

---

### Task 15: The new server installs shell integration only once it holds the server; the starter always prints a line (#520)

**Files:**
- Modify: `apps/server/src/lib.rs` (`Composition::shell_integration`, `ShellIntegration`, `compose`),
  `apps/server/src/upgrade.rs` (`serve`, `serve_plain`, `take_over`), `apps/server/src/main.rs` (`composition`)
- Modify: `crates/jetty-server/src/upgrade.rs` (`Upgrade::install_integration`),
  `crates/jetty-server/src/router/takeover/incoming.rs` (`IncomingEvent::Bound`), `takeover/new.rs`
  (`take_over_listening`)
- Modify: `apps/server/src/daemon.rs` (`take_over`)
- Test: `apps/server/tests/upgrade.rs`, `apps/server/tests/take_over.rs`, `crates/jetty-server/tests/upgrade_new.rs`
- Modify: `docs/adr/0055-the-upgrade-as-built.md`

**Interfaces:**
- Produces: `pub enum ShellIntegration { Now, Later }` beside `HookSocket`; `Upgrade::install_integration: Box<dyn FnOnce() -> Option<IntegrationDir> + Send>`;
  `IncomingEvent::Bound { listeners: Result<Listeners, String>, integration: Option<IntegrationDir> }`.

The rules: a `--take-over` server composes with `ShellIntegration::Later`. Taking over, its takeover thread runs
`install_integration` after `Released`, before it reports `Bound`; `take_over_listening` gives the result to the shells
before any deferred shell starts. Falling back to a plain start, it installs after `take_locks` succeeds. A `Busy`
answer installs nothing. The plain `jetty-server` start is unchanged (it composes after its locks). The starter prints
exactly one line on every path; with no state folder: "no state folder: <why>" and exit 1.

- [ ] **Step 1: Write the failing tests.**
  - `apps/server/tests/upgrade.rs`, `an_aborted_upgrade_leaves_the_old_builds_shell_scripts` (state: as
    `an_aborted_upgrade_leaves_the_old_server_working`): write a marker line into one file under the runtime folder's
    `shell-integration`, run the starter with `JETTY_TAKEOVER_FAIL=restore`: after the abort the marker is still there;
    a successful upgrade afterwards replaces it.
  - `upgrade_new.rs`, `the_scripts_are_installed_after_released_and_before_any_shell_starts`: the installer closure
    records its call; it is not called before `Released`, and is called before the first deferred `SpawnTerminal`.
  - `take_over.rs`, `a_starter_without_a_state_folder_prints_one_line`: `jetty-server --take-over` with `HOME` empty and
    no `XDG_STATE_HOME`: stdout is exactly one line, exit code 1.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the rules.
- [ ] **Step 4: Run** `cargo test -p jetty-server && cargo test -p jetty-server-app` — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055 "A cross-build contract", the starter: "The one exception: with no state folder it exits
  1 and prints no line." goes; revisions entry (#520).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(apps/server,jetty-server): install shell integration only once the server is held; the starter always prints a line" -m "Refs #520"`.

---

### Task 16: The new server's narrow failures: a stop after `Released`, the stages, the bounds (#520, #512)

**Files:**
- Modify: `crates/jetty-server/src/router.rs` (`Wake::Shutdown` while incoming), `crates/jetty-server/src/router/takeover/new.rs`
  (`abort_incoming`, `take_over_listening`, `injected`), `takeover/incoming.rs` (the thread's `Ready` write),
  `crates/jetty-server/src/upgrade.rs` (`TakeoverStage`), `apps/server/src/takeover_faults.rs`
- Test: `crates/jetty-server/tests/upgrade_new.rs`, `apps/server/tests/upgrade.rs`, `apps/server/src/takeover_faults.rs` tests

**Interfaces:**
- Produces: `TakeoverStage::Released` (named `released`); `TakeoverStage::ALL` of six in order; `Ready` now injected
  on the takeover thread at its write of `Ready` (it sends `Abort` instead and reports `Failed`).

The rules: a stop asked in stage `Binding` (after `Released`) is kept until listening starts, then the server stops as
any server does (`end_for_restart`: layouts saved, every terminal ended), within `Binding`'s own bounds; a second
`SIGTERM` still exits at once (today). A failed bind still aborts.

Ruling: the issue's "a panic in the old server between `Ready` and `Released`" needs no change — why: the router ends as
handed over on a panic past `Ready` (`router.rs`, `Err(_) if self.takeover.handed_over()`), and the new server counts
the closed channel and the old process's exit within `OLD_EXIT_WAIT` as `Released`
(`an_older_server_that_exits_after_ready_without_released_counts_as_released` pins the new side; the old side has no
test: NOT MEASURED, as no fault hook panics the old server) — cost if wrong: screens lost after such a panic.

Ruling: "an abort just after the go-ahead for `Ready` sends no `Abort`, so the old server waits out its 10 s" is false at
`e880563b`: `abort_incoming` shuts the channel down in every stage, so the old server's read ends at once (or it already
read `Ready`, the documented failure after `Ready`). Pinned by a test, no change.

- [ ] **Step 1: Write the failing tests.**
  - `upgrade_new.rs`, `a_stop_after_released_stops_the_server_once_it_listens` (state: a scripted old peer sending
    `Released`, with a `BindOwn` that blocks on a channel the test releases): `SIGTERM` in `Binding`; release the
    bind; the keeper gets `TakeOverResult { ok: true, .. }` then a `Close` for every terminal; the router ends clean.
  - `a_new_server_gives_up_when_the_state_part_does_not_come_within_its_bound` (#512): `takeover_wait` 200 ms; the
    peer says `Welcome` then nothing: within 1 s the peer reads `Abort` and the keeper `TakeOverResult { ok: false, .. }`.
  - `a_stop_after_the_go_ahead_for_ready_closes_the_channel_at_once`: the peer's reads end (end-of-file, after `Ready`
    or not) within 1 s, with `takeover_wait` 10 s.
  - `apps/server/tests/upgrade.rs`, `a_new_server_failing_after_ready_leaves_every_program_running` (#512, state: as
    `an_upgrade_keeps_a_busy_shell_and_its_screen`): `JETTY_TAKEOVER_FAIL=released`; afterwards the shell's pid is
    alive and, within `AWAIT_SERVER`, a server answers on the socket and lists the shell's terminal, whichever of the
    two orders the keeper saw (old exit or failure first).
  - `takeover_faults.rs`: the stage-name test covers `released`.
  - `an_abort_injected_at_each_stage_tells_the_old_server` iterates the stages before `Released` (it stays the abort
    test for those); `Ready` is now distinct from `Restore`.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL (the first and fourth; the third may pass at once — then
  break it once by skipping the shutdown in `abort_incoming` to show it can fail, and restore it).
- [ ] **Step 3: Implement** the rules and the stages.
- [ ] **Step 4: Run** `cargo test -p jetty-server && cargo test -p jetty-server-app --test upgrade` — Expected: all pass.
- [ ] **Step 5: Docs.** ADR-0055 "A server failing mid-upgrade" (the stop after `Released`); the abort tests' stage list
  in Consequences. Revisions entry (#520).
- [ ] **Step 6: Gate and commit.** `git commit -m "fix(jetty-server): a stop after Released stops once listening; Ready and Released are their own fault stages" -m "Refs #520 #512"`.

---

### Task 17: The relaunch's clipboard read: no stale paste, tested through its wait (#520, #512, #523)

**Files:**
- Modify: `crates/jetty-ui/src/app/upgrade/old_window.rs` (`relaunch_step`, `relaunch_for_test`, `last_paste`),
  `crates/jetty-ui/src/upgrade.rs` (`UpgradeUi`), `crates/jetty-ui/src/upgrade/relaunch.rs`, and where the window
  routes an `egui::Event::Paste` to a terminal (find it from `crates/jetty-ui/src/app/keys.rs`)
- Test: `crates/jetty-ui/src/app/upgrade/tests.rs`

**Interfaces:**
- Produces: `ClientApp::advance_relaunch(&mut self, r: Relaunching, now: Instant)` — the frame-free part of
  `relaunch_step` (the clipboard read and `go()`), called by `relaunch_step` and by tests; `relaunch_for_test` keeps
  only the token stand-in. `UpgradeUi::stale_paste_until: Option<Instant>`.

The rules: the frame's events are scanned for the clipboard's answer only while the read is outstanding. A read given up
(`CLIPBOARD_READ_WAIT` passed) leaves `stale_paste_until` = the moment it was asked plus `UPGRADING_WAIT`; until then
the next `Event::Paste` answers that read and reaches no terminal, search bar or Overview; it is cleared by that paste
or by the moment passing.

Ruling: swallow one late paste for up to `UPGRADING_WAIT` — why: egui gives a paste no request id, and text pasted into
a terminal that nobody asked for is worse than a paste the user repeats — cost if wrong: after a failed relaunch whose
clipboard read went unanswered, the user's first paste within 30 s is dropped.

- [ ] **Step 1: Write the failing tests** (state: an old window that got `Relaunch` after copying text, as
  `a_relaunch_carries_the_clipboard_only_while_this_window_owns_it` builds it):
  - `a_relaunch_waits_for_the_clipboard_until_its_read_wait`: with the token ready, 1 ms before asked +
    `CLIPBOARD_READ_WAIT` no relaunch job is sent; at asked + `CLIPBOARD_READ_WAIT` the job is sent carrying no
    clipboard text.
  - `a_late_clipboard_answer_after_a_failed_relaunch_reaches_no_terminal`: the read is given up, the worker answers
    the relaunch failed, then an `Event::Paste("old")` arrives: no `ClientMsg::Paste`; a second paste is sent.
  - `a_paste_after_the_stale_bound_is_pasted`: the late paste arrives after asked + `UPGRADING_WAIT`: it is sent.
- [ ] **Step 2: Run them to see them fail.** Expected: FAIL.
- [ ] **Step 3: Implement** the rules and `advance_relaunch`; the existing tests that used `relaunch_for_test` for the
  clipboard use `advance_relaunch` with their own `now`.
- [ ] **Step 4: Run** `cargo test -p jetty-ui` — Expected: all pass.
- [ ] **Step 5: Gate and commit.** `git commit -m "fix(jetty-ui): a late clipboard answer to a relaunch is never pasted" -m "Refs #520 #512 #523"`
  (#520 stays open for the "take failed" message, Task 13's ruling).

---

### Task 18: The remaining test gaps (#512)

**Files:**
- Test: `crates/jetty-core/src/lifecycle/restore/tests.rs`, `crates/jetty-persist/src/layouts/tests.rs`,
  `crates/jetty-protocol/tests/handoff.rs`, `crates/jetty-server/tests/takeover.rs`, `crates/jetty-ui/src/conn/tests.rs`,
  `crates/jetty-tray/src/conn/tests.rs`

Ruling: no end-to-end test of a refused client against a real server one protocol version ahead — why: it needs a
runtime override of `SUPPORTED_PROTOS` in the server's handshake and a harness running `jetty-ui`'s connection against
the server binary, while the scripted servers pin the client's side and the golden tests pin `Incompatible`'s bytes —
stays on #512.

- [ ] **Step 1: Write the tests** (each pins current behaviour, so show each failing once by breaking the code it pins,
  then restore it):
  - `restore/tests.rs`: `a_saved_workspace_or_tab_id_that_is_live_zero_or_past_the_limit_is_not_kept` (each of the
    three: a fresh id is issued and the workspace or tab is restored) and `ids_issued_during_the_restore_are_past_the_largest_kept`.
  - `layouts/tests.rs`: `workspace_and_tab_ids_out_of_range_are_dropped_keeping_the_workspace`, beside
    `an_id_out_of_range_is_dropped_keeping_the_terminal`.
  - `handoff.rs`: the over-cap tests assert the error each cap gives, not `is_err()`. First print each error to see its
    variant, then `assert!(matches!(err, …))`.
  - `takeover.rs`: `a_held_command_after_a_second_crash` — first find out: restore a layout whose terminal holds a
    command (a fresh shell under the kept id), end the server without a save, start again with that shell as the
    orphan and the same layout; record whether `TerminalView::held_command` is offered. The test asserts what you find;
    if the command is lost, file an issue (`bug`, naming this plan's filename) with the sequence, and note it in the
    ledger.
  - `conn/tests.rs`: `a_refusal_behind_a_failed_write_is_incompatible` uses `sends_ok = 0`, so the `Hello` write fails,
    as its doc says.
  - `jetty-tray/src/conn/tests.rs`: the fake server reads with a timeout (`set_read_timeout`), so a client that stays
    open fails the test within it instead of hanging.
- [ ] **Step 2: Run** `cargo test -p jetty-core -p jetty-persist -p jetty-protocol -p jetty-server -p jetty-ui -p jetty-tray`
  — Expected: all pass; name the counts.
- [ ] **Step 3: Gate and commit.** `git commit -m "test: the upgrade's remaining test gaps" -m "Refs #512"`.

---

### Task 19: Tidy-ups (#523)

**Files:**
- Modify: `crates/jetty-platform/src/unix/pty.rs` and `unix/child.rs` (one wait function), `apps/server/src/keeper.rs`
  and `crates/jetty-server/src/router/takeover/peer.rs` (`BUILD`), `crates/jetty-protocol/src/handoff.rs`
  (`TAKEOVER_MAX_PACKET`), `takeover/peer.rs` and `takeover/incoming.rs` (read buffers), `crates/jetty-ui/src/app/banner.rs`
  (`banner_clicked`; the issue's `app/view.rs` moved), `crates/jetty-term/src/ports/spawn.rs` (`TerminalIo::pause`),
  `crates/jetty-pty/src/io.rs` (`TerminalHandle::waker`), `crates/jetty-core/src/lifecycle/restore.rs` (`Kept`),
  `crates/jetty-persist/src/layouts.rs` (`encode_layout`, `decode_layout`'s error text), `apps/server/src/daemon.rs`
  (`take_over_args`), `apps/client/src/upgrade_port.rs` (`run_starter`), `apps/server/tests/upgrade.rs` (`NO_CTTY`),
  `crates/jetty-protocol/src/handshake.rs` (`client_handshake`'s doc), `crates/jetty-server/src/overview_view.rs`
  (imports), `crates/jetty-server/src/router/takeover/old.rs` (`pause_all`), `crates/jetty-pty/tests/adopt.rs`,
  `crates/jetty-ui/src/upgrade.rs` (`Ran`), `crates/jetty-ui/src/upgrade/relaunch.rs` (`CLIPBOARD_READ_WAIT`)

**Interfaces:**
- Produces: `jetty_server::BUILD` (one definition); `TAKEOVER_MAX_PACKET` in `jetty_protocol::handoff` (64 KiB, the
  largest takeover packet: a `TAKEOVER_CHUNK` and its framing); `TerminalIo::begin_pause(&self)` and
  `TerminalIo::await_pause(&self, deadline: Instant) -> Result<(), PtyError>` replacing `pause` (defaults: nothing,
  `Ok(())`); `Ran::new(outcome: TakeOver, held: Vec<String>)` and `Ran::into_parts(self) -> (TakeOver, Vec<String>)`.

Ruling: `pause_all` stops starting a thread per terminal: the port splits `pause` into a request and a bounded wait, and
the router requests every pause, then waits for each against one deadline — why: the slowest still bounds the wait,
with no thread at all — cost: a port change in `jetty-term` and `jetty-pty`.

Ruling: the banner texts formatted every frame in the upgrade's rare states stay as `banner()` does — why: they are
drawn only while a rare banner shows, and caching them means caching every banner — stays on #523.

- [ ] **Step 1: Each item as its own small change,** in this order, running the crate's tests after each:
  the wait function takes an optional waker descriptor (one function, `pty.rs`'s copy gone); one `BUILD`;
  `TAKEOVER_MAX_PACKET` sizes both takeover read buffers; `banner_clicked`'s inner `match` folded into the outer one;
  `await_pause`'s doc warns against calling it while holding the terminal's lock (a reader mid-batch cannot park);
  `TerminalHandle::waker` renamed for what it wakes (read `io.rs` to name it); `Kept` keeps only what the live check
  does not already know; `encode_layout` adds `debug_assert!` on the encode error before its `unwrap_or_default`;
  `decode_layout`'s `Newer` error says "saved layout"; `take_over_args` builds its list in order; `run_starter` names a
  pidfd open or wait error as such, not "did not end within 75s"; `NO_CTTY` from `rustix::fs::OFlags::NOCTTY` (or the
  crate the test already uses); `client_handshake`'s doc rewrapped to 120 columns; `overview_view.rs`'s imports in
  the project's grouping (std, external, crate); `pause_all` per the ruling; `an_adopted_terminal_starts_with_its_screen`
  reaps its child; `Ran`'s fields private behind `new`/`into_parts`; `CLIPBOARD_READ_WAIT` private if
  `git grep -n CLIPBOARD_READ_WAIT -- crates` finds it only in `relaunch.rs` and its tests (Task 17 may have used it in
  tests: then `pub(super)`).
- [ ] **Step 2: Run** `cargo test --workspace` — Expected: all pass; name the counts. Add a test only where an item
  changes behaviour: `pause_all_pauses_every_terminal_without_a_thread_each` (a scripted terminal records the thread
  its `begin_pause` and `await_pause` run on: the router's).
- [ ] **Step 3: Gate and commit.** `git commit -m "refactor: the upgrade's tidy-ups" -m "Refs #523"`.

---

### Task 20: The files the upgrade grew, reviewed for a split (#522)

Standards §1.3: "A file over ~400 lines, or a function over ~60, gets reviewed for a split." ADR-0054 (a new threshold)
was Rejected and #493 closed, so §1.3 as written is the rule; #522's "decided threshold" is ~400.

**Files:** the list in #522 (`gh issue view 522`), re-measured now: this plan changed several of them (`router.rs`,
`takeover/old.rs` and `new.rs`, `listener.rs`, `apps/server/src/keeper.rs`, `apps/keeper/src/table.rs`, the upgrade
test files), and the UI passes moved `jetty-ui`'s.

- [ ] **Step 1: Measure.** For each file #522 names, count the lines before an inline `mod tests {` (or the whole file
  when its tests are a separate file). Record the table (file, lines) in the ledger.
- [ ] **Step 2: Review each file over ~400.** Split along a seam that already exists in the file (a group of functions
  with one responsibility and its own types, or an inline test module into `<name>/tests.rs`), following the crate's
  existing module layout. Where no seam exists, add one sentence to the file's module doc saying why it stays whole.
  Never split by line count alone; never change behaviour.
- [ ] **Step 3: Run** `cargo test --workspace` after each file — Expected: the same counts as before the split.
- [ ] **Step 4: Gate and commit,** one commit per crate: `git commit -m "refactor(<crate>): split <file> along <seam>"
  -m "Refs #522"`; the last one `Fixes #522`.

---

### Task 21: Closing

**Files:**
- Delete: `docs/superpowers/plans/2026-12-13-upgrade-follow-ups.md`

- [ ] **Step 1 (before the closing steps, not inside them): Rebase onto `main`.** Look for another plan that touched
  the same files (`git log main --oneline -- crates/jetty-ui crates/jetty-server/src/router docs/adr/0055-the-upgrade-as-built.md docs/user/workspaces.md`;
  the UI structure and contrast plans edit `jetty-ui`). Rebase, rebuild, and re-check `PROTO_VERSION` and the layout
  format version: if another plan bumped either after Tasks 1 or 10, take the next value and fix the pins.
- [ ] **Step 2: The final gate.** `scripts/check.sh`, then `cargo test -p jetty-server-app --test upgrade` three times.
  Name the counts of each run. A failure is pre-existing only if it reproduces at `git merge-base main HEAD`.
- [ ] **Step 3: Land.** `scripts/land.sh` from the worktree; quote its `land: LANDED <sha> on main` line. Without it,
  say "on a branch, not landed" and stop.
- [ ] **Step 4: Close the issues, naming the sha.** `gh issue close N --comment "landed in <sha>"` for #513, #515, #516,
  #518, #522. For #510, #512, #519, #520 and #523, comment instead with each checklist item done and its sha, and the items
  left with this plan's ruling for each: #510 (the router blocked in one turn), #512 (the real server one version
  ahead), #519 (the state part's negotiation, owner ruling), #520 (the "take failed" keeper message), #523 (the banner
  texts per frame); close an issue whose every item is done. Read each back with `gh issue view N`.
- [ ] **Step 5: Retire this plan** per `docs/rules/process/specs-and-plans.md`, "Retiring", walking it section by
  section: what shipped is already in ADR-0055, ADR-0037, ADR-0034, `docs/user/` and the module docs (grep each for a
  distinctive run of the text placed); every item left is on its issue (Step 4); any issue filed by Task 18 is read
  back. `git grep -n 2026-12-13-upgrade-follow-ups` and turn each live hit into the rule it relied on. Delete the plan
  and commit `docs(plans): retire the upgrade follow-ups plan`, naming the sha that holds its last version; land it with
  `scripts/land.sh`. Remove the worktree and branch.
- [ ] **Step 6: Hand over to the owner:** the ledger; every `Ruling:` line of this plan with what Jetty does now, where
  it fails, and the cost (the boundaries the author set without an owner ruling, brought once); and #514's check
  (below).

## Closing notes

- **#514 is the owner's check after this lands,** on a real desktop, once on Wayland and once on X11, with two builds
  from this one on. Add to its checklist: with the layout unreadable, one old window reopens on the Overview and the
  rest close; a window launched with `--new-workspace --profile X` that runs Upgrade… ends in a new workspace with that
  profile; keys typed in the instant Upgrade… starts reach their shell once if the upgrade aborts.
- **#522 is in scope (Task 20):** ADR-0054 is Rejected (#493 closed), so §1.3's ~400-line review is the rule.
