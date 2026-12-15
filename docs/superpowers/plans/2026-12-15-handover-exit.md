# Handover Exit and Keeper Identity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flag: answered (2026-12-15).** The ruling on #661 first named exit code 3, and 3 is taken: a server that
refuses to start because another server uses its state folder exits 3 (`EXIT_STATE_IN_USE`,
`apps/server/src/daemon.rs:35`, documented at `apps/server/src/main.rs:17`). The owner then chose: `HandedOver` gets
**4**, and the state-folder refusal stays 3. No existing code changes its meaning.

**Goal:** A server that handed over says so with its own exit code, so the keeper stops inferring it and a clean stop is
always let go (#661). An upgrade's step-3 bind waits out a forked child's copies (#646). The single-window handoff's
second window is documented (#644). The keeper tells servers apart by pid and start, not pid alone (#660). A late orphan
no longer collides, runs unseen after an aborted upgrade, or joins an older "Recovered" (#604 a to c). Three gaps get
tests (#648, #655, #659).

**Architecture:** the keeper's table changes once, by this design; Tasks 1 and 4 build it in two steps that do not
rework each other.
- **Ownership is by `ServerId { pid, seq }`.** `seq` is the start sequence the table already keeps. An id is never
  reused in a keeper's life, so a dead server's id never matches a running one. Owners, parents, the upgrade's two
  sides and the keeper's per-server maps all use it. Pids appear only where a message or the OS names one.
- **There is no `given_back` mark.** `ServerEnd` has three values, read from the exit code: `Clean` (0) lets go of what
  the server owns; `HandedOver` (4) and `Crashed` (anything else) leave it for a restarted server.
- **There is no new keeper message.** A refused `Register` stays a logged refusal. The id collision that caused it is
  prevented at its source: after a take that was not whole, `jetty-core` leaves a gap before the next id.
  `KEEPER_PROTO` stays 3 and `PROTO_VERSION` is untouched.

**Tech Stack:** Rust 1.100, edition 2024. No new dependency.

**Spec:** the issues.
- #661 (owner ruling; its code is now 4, see above): "`HandedOver` exits with its own code (3). The keeper reads "handed over" from the code, the
  `given_back` mark goes, and a clean stop is always let go. Document the code and check every observer of the exit
  status."
- #646 (owner ruling): "in the upgrade's `bind`, wait for both locks and both sockets within one deadline, as
  `while_held` does in the tests, with a unit test that injects a holder. A second server on the same state folder being
  refused up to that deadline later is accepted."
- #644 (owner ruling): "accept the second window and document it in ADR-0031 and ADR-0055. No new relaunch flag."
- #660: a restarted server that gets the crashed server's pid looks like the owner of its terminals, so `TakeOrphans`
  hands it nothing and the programs run unseen.
- #604: (a) a late orphan whose id this server already issued is closed, and this server's own terminal was refused by
  the keeper; (b) a late orphan during an upgrade that aborts stays in the keeper, unseen; (c) late orphans and the
  "Recovered" name.
- #648: no client test parses the relaunch lines that carry `--relaunched`.
- #655: no test has a real exiting server cut a window's handshake and the window then start a new server.
- #659: three keeper behaviours have no real-process test: an orphan's exit while no server owns it (#439), two
  starters at once, and the direct send of a `Register`.

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §2, §3; ADR-0034, ADR-0037, ADR-0050, ADR-0055.

**Where it can be cut:** Tasks 1 to 3 are the owner-ruled items and can land alone. Tasks 4 to 6 (bugs) are the second
landing. Tasks 7 to 9 (tests only) are the third; drop from the end. A cut leaves its issues open with a comment.

## Already done (close or trim at landing)

- #604 (c), first bullet (a user's own "Recovered" makes every late orphan open another workspace): fixed in faa9fc7c
  and cf7a63f6. The recovered workspace is now `Recovered-2`, `recover_late` finds it by `is_recovered_name`
  (`crates/jetty-core/src/lifecycle/restore.rs:25`, `:495`), and
  `a_late_orphan_skips_a_workspace_the_user_named_recovered` pins that a late orphan never joins the user's. The second
  bullet (a restored older "Recovered") is still live: `find` takes the lowest id. Task 5 fixes it.
- #604 (e) and (f): ticked in the issue (1664100a). (d), as reworded there, describes intended behaviour: no code.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #661: the number | Handover 0; state folder in use 3 | Handover 4 (the owner's answer), state folder in use stays 3. A starter reads the second code to print its reason, so the two must differ. Only `daemon.rs` reads it, from a server of its own executable. | Renumbering the refusal: an older build's refusal would read as a handover. Sharing 3 would make the keeper read a refusal as a handover, and a starter report a handover as "another server uses the state folder". |
| #661: what `HandedOver` means in the table | `Clean`, or `Crashed` with the mark | What the server still owns is kept and is a reason to restart, as for `Crashed`. After a success it owns nothing and another server runs, so the keeper waits. | Treating it as `Clean` ends every program when an upgrade fails after `Ready`. |
| #661: a starter that sees code 4 | Code 0: asks the socket once more, then says "exited without starting" | `StillStarting` if nothing answers: the newer server is binding. The window's own retry covers it. | A false "the server exited at start (exit status: 4)". |
| #661/#660: a mixed keeper and server | – | Accepted as in the matrix below; no compatibility code (today's build is a private release candidate). | A keeper that also guesses for older builds keeps the mark this ruling removes. |
| #646: the deadline | `LOCK_WAIT` 10 s, then `SOCKET_FREE_WAIT` 2 s per socket; the state lock tried once | One `LOCK_WAIT` deadline for all four, each tried at least once. An answering socket no longer ends the wait. Binding is bounded by 10 s instead of 14 s, so `TAKEOVER_BOUND` and the windows' `AWAIT_SERVER` still hold. | Separate waits add up and need their own sum in ADR-0055. |
| #660: the key | pid, with `old_seq` in the upgrade only | `ServerId` everywhere, the keeper's maps included: between a server's reaping and its decision (up to `DECIDE_WAIT` 2 s) its pid is free, and a new server could get it and overwrite its entry. | Only the table's owner field: the maps in `keeper.rs` keep the same confusion. |
| #604 (a) | Collision: the orphan is closed, our own terminal runs unprotected | **Fix, in `jetty-core`:** when the take was not whole, skip `LATE_ID_ROOM` = 65,536 ids. An unsaved id is at most a few past the last saved one, since creating a terminal saves at once (#444). A slow start costs 65,536 of 2^62 ids; the tray menu lists terminal ids below 2^29, so it copes with about 8,000 slow starts. | An explicit answer to a refused `Register` (protocol 4, every fake): it reports the collision after both programs already carry the same `JETTY_TERMINAL_ID`, so their agent hooks stay crossed. Asking the keeper for its ids first waits on the same slow keeper. |
| #604 (b) | Copies dropped; unseen until the server next ends | **Fix:** the old server keeps the orphan while its handoff runs; an abort takes it over, a stop closes it, a success drops the copies (the new server took it from the keeper). Cost: one field and three arms. | Asking the keeper again after an abort: it no longer counts as an orphan, so the keeper sends nothing. |
| #604 (c) | Joins the recovered workspace with the lowest id | **Fix:** joins the one with the highest id. Ids only grow and a restore issues past every saved one, so that is this run's. No persisted marker, so no layout format change. | A saved marker: a layout version for a case that lives only within one run. |
| #659, item 1 | Not tested end to end | **Build**, with a hold in the server's `test-hooks` feature, not a keeper feature: the server's tests run whatever `jetty-keeper` was built beside them, so a feature-built keeper cannot be relied on. | A keeper feature makes the result depend on which command built the keeper last. |
| #659, item 2 | Only the keeper's lock wait is pinned | **Leave filed.** Both keepers can be held on `keeper.lock` by the test, but the case then races two production 2 s bounds (`KEEPER_LOCK_WAIT`, `DAEMON_WAIT`), so a loaded machine fails it. | A flaky gate test for a seam `apps/keeper/tests/start.rs` pins. |
| #659, item 3 | Unit tests only | **Build**, last and first to cut: the server kills itself right after `register` returns. | – |
| #655: how much is real | Pieces apart | A real server, the real `Connection` and the real retry connect, in `tests/e2e`. `ClientApp::take_end` stays pinned by its unit tests: it needs an egui context and five port fakes, which that crate excludes. | About 150 more lines of fakes for one `match` already tested. |

**What each pairing does (#661).** The first upgrade to this build is the first row with an old server, which exits 0
under the old keeper's mark: unchanged.

| Keeper | Server that exits | Result |
|---|---|---|
| older (has the mark) | this build, handed over (4) | Read as a crash. Success: it owns nothing and another server runs, so the keeper waits. Failure: restarted for what it got back. Right in both. |
| older | this build, stopped (0) | Clean, unless marked: today's #661 bug lasts until that keeper exits. |
| this build | older, handed over (0) | Clean. Right after a success. After a failure past `Ready`, the programs given back are let go. Needs an older server started under a newer keeper, then such a failure. Accepted. |
| this build | older, state folder in use (3) | Read as a crash, as today: the code keeps its meaning. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh handover-exit`, then `cd ~/Solutions/jetty-handover-exit`
  (branch `plan/handover-exit`) or use absolute paths. Never the EnterWorktree tool. Never commit on `main`.
- TDD. Show each new test failing once against the break its step names, then revert the break.
- The gate is `scripts/check.sh`, with counts reported ("Passed: N, Failed: 0"). It can take an hour on this shared
  machine: between commits, the touched crates' tests, clippy, fmt and doc are enough; the full gate runs at each
  task's end and in `land.sh`.
- `apps/server` process tests run the `jetty-keeper` and `jetty` beside the server. Before running them alone:
  `cargo build -p jetty-keeper-app -p jetty-client-app`.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests: use the bounded `poll`, `wait_until` and
  `recv_timeout` helpers. Nothing new blocks the router thread or a PTY read loop.
- No test signals or connects to the user's own keeper or server: use the sandboxes in `apps/*/tests/support`.
- **In flight beside this:** one session of the engine and UI lane (vt-rulings, activity-copy or links-hover). Shared
  files could be `crates/jetty-ui/src/lib.rs` (Task 9 adds one name) and `scripts/release-gate.sh` (Task 8 adds two).
  Keep those edits additive and rebase before landing. saved-state runs after this plan in the same lane and edits
  `lifecycle/restore.rs` and `router/restore.rs` next.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **An upgrade that fails after `Ready`.** The old server has exited 4 and was given its terminals back: its programs
   must survive. Pinned at the table, the rig and with real processes (Task 1).
2. **A clean stop after an aborted upgrade.** The server exits 0 with terminals the keeper still lists (its link was
   lost): they are let go, nothing restarts. Pinned by Task 1's table and rig tests.
3. **A pid reused while its old server is undecided.** The new server must keep its own entry, connections and
   terminals when the old one's exit is decided. Pinned by Task 4's rig tests.
4. **Every slow start leaves a gap, with an empty layout too.** The early return for "nothing to restore" must not skip
   it. Pinned by Task 5's router test.
5. **A late orphan during an upgrade that then succeeds** must be neither closed nor taken over here: the new server has
   it. Pinned by Task 6.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts in the ledger.
- [ ] `git log --oneline 9d1090dc..main -- apps/keeper apps/server crates/jetty-protocol/src/keeper.rs
      crates/jetty-server/src/router crates/jetty-core/src/lifecycle crates/jetty-core/src/ids.rs
      crates/jetty-ui/src/conn tests/e2e`. Read each diff and adjust the tasks with a ruling.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'given_back\|old_seq\|is_server(' -- apps/keeper`
      - `git grep -n 'EXIT_STATE_IN_USE\|exits 3\|exits 0\|exit(0)\|at once with success' -- apps crates docs`
      - `grep -n 'fn bind\|fn listen_freed\|SOCKET_FREE_WAIT' apps/server/src/upgrade.rs`
      - `grep -n 'fn late_orphan\|is_active()\|is_empty() && adopted' crates/jetty-server/src/router/restore.rs`
- [ ] Re-run the observer search and compare it with the list in Task 1:
      `git grep -n 'ServerExited\|HandedOver\|ChildExit::Code\|Served::' -- apps crates scripts tests`. A new observer
      joins Task 1.
- [ ] Confirm no script or unit file reads the server's exit code:
      `git grep -n 'jetty-server' -- scripts packaging '*.service' '*.desktop'`. Record the result.

## Task 1: A server that handed over exits 4 (#661)

- **Files:**
  - Pure move first: `daemon.rs`'s inline tests to `apps/server/src/daemon/tests.rs` (the file is 643 lines).
  - Modify `crates/jetty-protocol/src/keeper.rs`; `apps/keeper/src/table.rs`, `table/upgrade.rs`, `keeper/exits.rs`,
    `main.rs` (docs); `apps/server/src/main.rs`, `daemon.rs`; docs in `crates/jetty-server/src/run.rs:19-24` and
    `router/takeover.rs:30`.
  - Tests: `table/tests/ends.rs`, `keeper/tests/takeover.rs` (two codes changed in place), new
    `keeper/tests/handed_over.rs`, `daemon/tests.rs`, `apps/server/tests/upgrade.rs`.
  - ADR-0037, ADR-0055.
- **Interfaces (Produces):**
  - `jetty_protocol::keeper::SERVER_HANDED_OVER: i32 = 4`: the exit code of a server that handed itself over. The keeper
    and the server share it, so it lives with their protocol. Not a wire change.
  - `ServerEnd::HandedOver`, beside `Clean` and `Crashed`. `Exited::let_go` is `Some` for `Clean` only.
  - `EXIT_STATE_IN_USE: u8 = 3` in `daemon.rs` stays as it is.
- **Requirement, every observer:**
  - `keeper/exits.rs` `on_exit`: 0 → `Clean`, `SERVER_HANDED_OVER` → `HandedOver`, the rest and signals → `Crashed`.
    Log a handover at `info`. The "exit 0 after a failed upgrade" log arm in `decide_server_exit` goes.
  - `table.rs`: `given_back` goes, with its use in `server_exited` and `end_takeover` and its docs. A failed upgrade
    still gives the moved terminals back.
  - `main.rs`'s `Served::HandedOver` arm exits with the constant.
  - `daemon.rs` `wait_for_start`: an exit with the constant asks the socket once more, as 0 does. With no answer it is
    `StillStarting`.
  - `daemon/keeper/take_over.rs` `wait_took_over`: unchanged. It watches the new server, which cannot hand over before
    it took over; its line prints any code.
  - `jetty-server`'s `Served` consumers return the enum, not a code: docs only.
- **Tests:**
  - `table/tests/ends.rs`, from `mid_upgrade()`:
    - `a_handed_over_server_given_its_terminals_back_is_restarted_for_them`: replaces
      `a_clean_exit_after_a_failed_upgrade_gave_terminals_back_is_a_crash`, with `HandedOver`. Expect `restart()`,
      `let_go: None`, and both terminals held.
    - `a_clean_exit_after_a_failed_upgrade_lets_go_of_what_it_got_back`: the same state with `Clean` → `Exit`,
      `let_go: Some(2)`, table empty. Break: the mark.
    - `a_handed_over_server_that_owns_nothing_is_not_restarted`: after `end_takeover(true)` → `Wait`; and with no
      other server and nothing held → `Exit`.
  - `keeper/tests/handed_over.rs`, from `paired(&mut rig)`, after `TakeTerminals` and
    `TakeOverResult { ok: false }`, the new server gone:
    - the old one exits `Code(4)`: one more server is spawned and both programs are `held()`;
    - the old one exits `Code(0)`: nothing is spawned and both programs are `hung_up()`.
    - Break: map 4 to `Clean`.
  - `keeper/tests/takeover.rs:256` and `:422`: the old server of these upgrades exits with the constant, as it now
    does.
  - `daemon/tests.rs`: `a_server_that_handed_over_is_still_starting_until_its_successor_answers`: answers on the second
    ask → `Answers`; never → `StillStarting`, and `start_failure` is `None`. Adversarial: code 3 still gives the state
    folder line, code 4 never does. `the_exit_codes_are_distinct`: 0, 1, 2, the two constants, `EXIT_BUSY`, 101, 130
    and 143.
  - `apps/server/tests/upgrade.rs`, real processes:
    - `an_upgrade_keeps_a_busy_shell_and_its_screen` also asserts that the keeper's log line for the old pid's exit
      shows `Code(4)`;
    - `a_new_server_failing_after_ready_leaves_every_program_running` asserts the same and otherwise stays as it is: it
      is the proof that nothing is lost without the mark.
- **Docs:** `apps/server/src/main.rs`'s module doc gets one list of the exit codes: 0 stopped or stepped aside; 1 an
  error, or an upgrade's new server that did not take over; 2 usage; 3 state folder in use; 4 handed over; 130 and 143 a second
  signal. ADR-0037 "A server that dies is replaced at once" loses its exception and gains the code. ADR-0055
  "A cross-build contract" gains an item for the code. Both: `; revised <date> (#661)` and a `## Revisions` entry with the
  replaced text (`docs-and-rules.md`).
- [ ] Move the daemon tests; equal counts before and after. Commit
      `refactor(apps/server): the daemon's tests load from their own file` (`Refs #661`).
- [ ] Red, implement, breaks, full gate. Commits: `feat(jetty-protocol): the exit code of a server that handed over`,
      `fix(apps/keeper): a handover is read from the exit code, and a clean stop is always let go`,
      `fix(apps/server): a server that handed over exits 4`,
      `docs(adr): the handover's exit code` (each `Refs #661`). If one alone does not build, fold it into the next.

## Task 2: The upgrade's bind waits for both locks and both sockets within one deadline (#646)

- **Files:** `apps/server/src/upgrade.rs`, new `upgrade/tests.rs`; `apps/server/src/state_lock.rs`; ADR-0055.
- **Interfaces:**
  - `state_lock.rs`: `pub(crate) fn while_held<T>(take: impl FnMut() -> Result<T, PlatformError>, pause: &mut impl
    FnMut(Duration) -> bool) -> Result<T, PlatformError>`. It tries again after `pause(HELD_RETRY)` (20 ms) while the
    error is `AlreadyRunning` or `StateInUse`, and returns the last error once `pause` says the time is up.
  - `upgrade.rs`: `bind` keeps its signature and calls `bind_within(dir, socket, state, pause: &mut impl
    FnMut(Duration) -> bool)`, with one deadline of `LOCK_WAIT`.
- **Requirement:** in order: the server lock, the state lock, the server socket, the hook socket, each through
  `while_held` with the same `pause`.
  - An answering socket does not end the wait: the caller already knows the old server released.
  - A state lock still held at the deadline is an error; any other state lock failure runs without it, as
    `take_state_lock` does (share that arm).
  - A hook socket still held at the deadline is logged and the server runs without it, as today.
  - `SOCKET_FREE_WAIT`, `SOCKET_RETRY` and `listen_freed` go. A plain start (`take_locks`) is unchanged: a second
    server still exits at once.
- **Tests (`upgrade/tests.rs`).** Use real files in a temp dir (mode 0700). An `flock` belongs to the open file, so a
  second open in the same process is a real holder; a `UnixListener` the test holds is a forked child's socket copy. The
  injected `pause` drops holders, so no test sleeps.
  - `bind_waits_for_every_holder_in_turn`: all four held; each `pause` drops one, in the order they are taken. `Ok`
    with hooks and locks; exactly 4 pauses.
  - `an_answering_socket_does_not_end_the_wait`: the server lock and the server socket held, both dropped at the third
    pause → `Ok`. Break: the old `take_lock` with `answers`.
  - `a_state_lock_held_to_the_deadline_is_an_error`: `pause` returns `false` at its third call. The error's chain holds
    `StateInUse`, and the server socket was not bound (its path does not exist).
  - `the_holders_share_one_deadline`: a `pause` with a budget of 5 across the whole call; the server lock is freed at
    the 4th and the state lock never → an error after 5 pauses. Break: a fresh deadline per step.
  - `without_its_hook_socket_the_server_still_binds`: the hook socket held past the deadline → `Ok`, `hooks: None`.
- **ADR-0055:** "Every bound" (the new server and keeper items: no `SOCKET_FREE_WAIT`; the sum is 44 s) and "A stop
  after `Released`". Revision entry as in Task 1.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(apps/server): an upgrade's bind waits out a forked child's copies of its locks and sockets` (`Refs #646`).

## Task 3: The second window of a handoff during an upgrade is documented (#644)

- **Files:** ADR-0031, ADR-0055; the doc comment of `waiting_args` (`router/takeover/old.rs`).
- **Requirement:**
  - ADR-0031, "The launch handoff", gains an item: a launch handed off while an upgrade runs comes back as a window of
    its own, with the launch it asked for. Reason: a relaunched window never hands off, since handing off again would
    need a relaunch flag every later client must parse, for a launch made within the few seconds an upgrade takes.
  - ADR-0031, "Consequences": the bullet on paths that open a second window names this one as the accepted exception.
  - ADR-0055's "(#644)" cost sentence says it is accepted, and why no flag is added.
  - Both get the status and `## Revisions` entry; ADR-0031 has no such section yet.
- [ ] Docs, then `scripts/check.sh`. Commit `docs(adr): a launch handed off during an upgrade opens its own window`
      (`Refs #644`).

**First cut point:** land here if the session must stop.

## Task 4: The keeper tells servers apart by pid and start (#660)

- **Files:** `apps/keeper/src/table.rs`, `table/upgrade.rs`, `keeper.rs`, `keeper/{exits,terminals,upgrade}.rs`,
  `lib.rs`; the table's tests (signatures only); new `table/tests/ids.rs` and `keeper/tests/ids.rs`; `main.rs`'s
  module doc (the two sentences on "known by its start, not its pid alone").
- **Interfaces:**
  - `pub struct ServerId { pid: u32, seq: u64 }`: `Copy`, `Eq`, `Hash`, `Debug`; fields private;
    `pub fn pid(self) -> u32`.
  - `Table::server_started(..) -> ServerId`. `Table::server_named(&self, pid: u32) -> Option<ServerId>`: the one
    started last with that pid, not yet decided. `Table::runs(&self, ServerId) -> bool` replaces `is_server`.
  - `server_info`, `register`, `close`, `server_exited`, `take_orphans`, `begin_takeover`, `takeover`,
    `take_terminals`, `end_takeover` and `OrphanExit::Tell` take or give `ServerId`. `held()` and `servers()` still
    give pids, for the wire.
  - `Takeover::old_seq` goes: "the old server still runs" is `runs(old)`.
- **Requirement in the keeper:**
  - A connection's server is resolved once, at `Accepted` (always sent before its `Hello`,
    `apps/keeper/src/conn.rs:134`), and kept: `open: HashMap<u64, Option<ServerId>>`, and the id in `Conn`.
    `server_conns`, `starters`, `connected` and `reaped` are keyed by `ServerId`.
  - `on_exit(pid)` means a server only if `server_named(pid)` is one not already in `reaped`; else it is an orphan's
    exit. A reaped server's pid is free, and an orphan's or a new server's process may hold it.
  - `HandoffChannel { old }` sends the pid; `TakeTerminals { from }` is checked against the upgrade's old server's pid,
    from its new server only.
- **Tests:**
  - `table/tests/ids.rs`. State: `started(10)` registers `T1` (program 100) and crashes; a server with pid 10 starts
    again.
    - `a_restarted_server_with_the_crashed_ones_pid_is_handed_its_terminals`: `take_orphans` gives `T1`; its own close
      of it is `TakenOver`.
    - `an_orphans_exit_is_kept_though_a_server_with_its_owners_pid_runs`: before the take,
      `orphan_exited(100, Some(4))` → `Kept`, not `Tell`.
    - `a_clean_exit_lets_go_only_of_its_own_terminals`: the second server registers `T2`, takes nothing and exits
      `Clean` → `let_go: Some(1)`; `T1` stays held.
    - Break for all three: `runs` compares the pid alone.
  - `keeper/tests/ids.rs`. `FakeProcs`' `next` is set back so a spawn reuses a pid.
    - `a_server_restarted_with_the_crashed_ones_pid_takes_its_terminal_over`: the `Orphan` arrives with its 2
      descriptors.
    - `a_server_given_an_undecided_servers_pid_keeps_its_own_identity`: server A is reaped with its connection open; a
      starter starts B with A's pid; B connects and registers `T2`; then A's connection ends. A's `T1` is an orphan, B
      still runs, `T2` is B's, nothing is restarted, and a `List` names both terminals.
    - `an_orphan_given_a_reaped_servers_pid_is_not_taken_for_the_server`: A is reaped and undecided; an orphan of an
      earlier server whose program has A's pid exits with 4 → its exit is told or kept, and A's is still decided once.
  - The existing reused-pid tests in `table/tests/upgrade.rs` stay green with ids in place of pids.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(apps/keeper): servers are told apart by pid and start, so a reused pid strands no terminal` (`Refs #660`).

## Task 5: A late orphan's id stays free, and it joins this run's "Recovered" (#604 a, c)

- **Files:**
  - Pure moves first: the late-orphan tests of `lifecycle/restore/tests/adopt.rs` (561 lines) to
    `restore/tests/late.rs`, and those of `router/restore/tests.rs` (608 lines) to `router/restore/late_tests.rs`.
  - Modify `crates/jetty-core/src/ids.rs`, `lifecycle/restore.rs`, `lib.rs` (one re-export); `crates/jetty-server/src/router/restore.rs` (and its
    module doc), `router/test_support.rs` (an orphan keeper whose list is not whole).
- **Interfaces:**
  - `IdGen::leave_room(&mut self, n: u64)`: the next id moves `n` further on, clamped below `ID_LIMIT` as `skip_past`
    is.
  - `pub const LATE_ID_ROOM: u64 = 1 << 16` in `restore.rs`. A reserving restore leaves it after `skip_past`, whether or
    not anything was saved or adopted.
  - `Model::issue_after(&mut self, other: &Model)`: ids issued from now on are past every id `other` issued or skipped.
- **Requirement in the router:**
  - `restore_layouts` returns early for "nothing saved, nothing adopted" only when the list was whole.
  - `recover_orphans` calls `issue_after` with the model it replaces, so a panicking restore does not undo the gap.
  - `recover_late` picks, among the workspaces it may join today, the one with the highest id.
  - The "another program holds the id" branch of `late_orphan` stays as a guard. The module doc drops "Rare: …" and the
    paragraph on the unprotected terminal, and says why a collision cannot happen now and what bounds it.
- **Tests:**
  - `ids.rs`: `room_left_is_never_issued`, and near `ID_LIMIT` it clamps.
  - `restore/tests/late.rs`:
    - `a_reserving_restore_leaves_room_for_unsaved_ids`: `restore_reserving` of `saved_ids_workspace(40, 41, 42)` →
      every fresh id is past 42 + `LATE_ID_ROOM`. Then `recover_late(43)` and `recover_late(42 + LATE_ID_ROOM)` are
      both taken.
    - The same with an empty layout: `recover_late(1)` is taken after a window attached.
    - Adversarial: plain `restore` leaves no gap (the next id is 43).
    - `a_late_orphan_joins_this_runs_recovered_not_a_restored_one`: the layout holds an unrenamed "Recovered" (id 40),
      and adopted 9 makes `Recovered-2`; `recover_late(5)` joins the second. Then, with the second full (the state in
      `tests/capacity.rs:141`), the next joins the first. Break: `find` in id order.
  - `router/restore/late_tests.rs`: `a_late_orphan_is_taken_though_nothing_was_saved`. State: the not-whole keeper and
    an empty store; `take_orphans`, `restore_layouts`, `attach(1, Default)`; then `LateOrphan` with id 2. It is held, no
    `Close` was sent, and the window's terminal is past `LATE_ID_ROOM`. Break: restore the early return.
  - `a_restore_that_panics_keeps_the_room`: the state of `a_restore_that_panics_recovers_every_orphan` with the
    not-whole keeper.
- [ ] Moves with equal counts; one `refactor(<crate>)` commit each (`Refs #604`).
- [ ] Red, implement, breaks, full gate. Commits
      `fix(jetty-core): a restore that may see late orphans leaves their ids free` and
      `fix(jetty-server): a late orphan never meets an id this server issued` (`Refs #604`).

## Task 6: A late orphan during an upgrade is taken over if it aborts (#604 b)

- **Files:** `router/takeover/held.rs`, `takeover/abort.rs`, `takeover.rs` (docs), `router/restore.rs` (`late_orphan`
  and the module doc); new `takeover/tests/late_orphans.rs`.
- **Requirement:**
  - `late_orphan` while `takeover.handing_over()`: the orphan, with its descriptors and exit receiver, joins `Held`.
    While this server is the new one (`is_incoming()`): dropped, as today.
  - Abort: once the state is `Idle` and the held exits are applied, each held orphan goes through `late_orphan`, before
    any command is replayed.
  - Stop (`abort_takeover_for_stop`): each is closed in the keeper (`close_orphan`).
  - `Ready` (`release_to_new_server`): the copies drop with `held.take()`; no `Close` is sent. The new server took the
    terminal from the keeper under its own id; one no layout names goes to "Recovered".
- **Tests.** Lift the hand-built `Handoff` out of
  `the_bound_restarts_when_the_state_part_is_sent_and_passing_it_aborts` (`takeover/tests.rs:272`) into a helper both
  files use. Orphans come from `late(id, pid)` (now in `router/restore`'s tests; move it to `test_support.rs`) and the
  calls from `orphan_keeper`.
  - `a_late_orphan_during_a_handoff_is_taken_over_after_an_abort`: nothing while the handoff runs; after the peer's
    `Failed`, it is in "Recovered", held, with 0 closes. Break: drop it, as today.
  - `a_late_orphan_during_a_handoff_is_closed_by_a_stop`: `Wake::Shutdown` → 1 close, not in the model.
  - `a_late_orphan_during_a_handoff_is_left_to_the_new_server`: `PeerEvent::Ready` → 0 closes, not in the model.
  - `a_late_orphan_that_exits_during_a_handoff_ends_after_the_abort`: its exit code is sent before the abort; the
    terminal is taken over, then ends with that code.
  - The existing `a_late_orphan_during_an_upgrade_is_left_with_the_keeper` (the new server's side) stays.
- [ ] Red, implement, breaks, full gate. Commit
      `fix(jetty-server): a late orphan held during an upgrade is taken over when it aborts` (`Refs #604`).

**Second cut point.**

## Task 7: The client parses every relaunch line (#648)

- **Files:** `apps/client/src/window_launch/tests.rs`.
- **Test:** `every_relaunch_line_parses_to_its_target`. For each of `launch_target_samples()`, and for no target flag at
  all, take the arguments of `launch::relaunch_command(exe, &args, None, fd)`, with `fd` `None` and `Some(7)`, so the
  line is the one production builds. Each parses; `relaunched` is `Some` with that descriptor; the target equals the
  sample, or a plain `AttachTo::Default` with no Overview request; and `may_hand_off` is false (Task 3's documented
  behaviour).
- Break: the parser refuses `--relaunched` without a target flag.
- [ ] Write, break, gate. Commit `test(apps/client): every relaunch line an older server sends parses` (`Refs #648`).

## Task 8: Two keeper behaviours with real processes (#659, items 1 and 3)

- **Files:** `apps/server/src/test_hooks.rs`, `main.rs` (one `#[cfg(feature = "test-hooks")]` call at the top of
  `serve`, after the log opens), `apps/server/src/keeper.rs` (one in `register`); new `apps/server/tests/orphans.rs`;
  `scripts/release-gate.sh` (`BINARY_ENV`: `scripts/tests/repo.test.sh` fails on an unlisted variable).
- **Hooks (the model is `takeover_faults`'s hold):**
  - `JETTY_TEST_HOLD_START=<path>`: a starting server waits, before its locks and its keeper link, while a file exists
    at the path, for at most 20 s; then it logs at `warn` and goes on. The first server starts with no file.
  - `JETTY_TEST_KILL_AFTER_REGISTER=<path>`: when `register` has returned from its send and a file exists at the path,
    it removes the file and sends its own process `SIGKILL`.
- **Tests (`tests/orphans.rs`, with `support::keeper`):**
  - `an_orphan_that_exits_before_a_server_takes_it_is_closed_at_the_next_start`:
    - Two tabs. The second runs `while [ ! -e <go> ]; do sleep 0.1; done; exit 7` in its shell.
    - Poll `layouts.json` until it names both terminals. Write the hold file, then kill the server.
    - Write `<go>`. Poll the keeper's log for "its exit is kept for the next server". Remove the hold file.
    - The new server shows the workspace with one tab, the first shell still runs (`same_shell`), and the server's log
      has the ended line with the second terminal's id and `Some(7)`.
    - Break: `take_ended` returns nothing.
  - `a_terminal_registered_the_instant_its_server_dies_is_taken_over`: write the kill file, send `NewTab`, and wait for
    the server to exit without reading the tab's view. The next server has a terminal the first view did not, whose
    shell is the keeper's child. Share the search loop of `a_tab_killed_the_moment_it_shows_is_taken_over` by moving it
    to `support/keeper.rs`. Break: `Queue::send` always queues and `write_loop` parks before its first send.
- [ ] Red (each break), green, run the file 20 times in a row and report the count, full gate. Commit
      `test(apps/server): an orphan's exit and a fresh terminal survive a real crash` (`Refs #659`).

## Task 9: A real exiting server cuts a handshake, and the window starts a new one (#655)

- **Files:** `crates/jetty-ui/src/conn/connect.rs`, `conn/mod.rs`, `lib.rs` (`connect_or_start_at` becomes
  `#[doc(hidden)] pub`, for `tests/e2e`, with its doc saying so); `tests/e2e/src/lib.rs`
  (`Server::start_in(runtime: Arc<TempDir>)`, which `start` calls); `tests/e2e/tests/connection.rs`.
- **Hold:** no production hook. The window connects to a listener the test owns, which connects on to the real server
  but passes nothing on, in either direction, until the test lets it. The window's `Hello` so waits in the relay.
- **Test:** `a_window_cut_by_an_exiting_server_starts_the_next_one`.
  1. Connect the held window through the relay. Then attach a second window: the server accepts in order, so the first
     connection is accepted once the second is welcomed.
  2. The second window sends `QuitAll`. Wait for its end and for `server.sock` to be gone.
  3. Let the relay go. The held window ends `ServerGone` with `proto()` `None`: what `take_end` retries on.
  4. `connect_or_start_at` at the same path, with `conn.attach()` and `ServerStart::IfSocketGone`; its `start` starts a
     second `Server` in the same folder. The connection becomes `Ready`, `start` ran exactly once, and it shows a
     workspace with a terminal.
- Breaks: `handshake` sends `Welcome` though the server is exiting (step 3 fails); `socket_gone` is always false
  (step 4 waits `AWAIT_SERVER` and fails).
- [ ] Red (each break), green, run it 20 times in a row and report the count, full gate. Commit
      `test(e2e): a window cut by an exiting server starts the next one` (`Refs #655`).

## Task 10: Close the plan

- [ ] **Follow-ups.** Before landing, do what the work and its reviews turned up in the files this plan changed, if it
      needs no owner decision and takes about half a day or less. File and recommend the rest. One is known now:
      - A server started by a starter while a crashed one is still undecided (up to `DECIDE_WAIT` 2 s, when a copy of its
        socket outlives it) asks `TakeOrphans` too early, gets none, and no later push exists. Read `take_orphans` and
        `decide_due` after Task 4 to confirm it, then file it: the fix changes when the keeper answers.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and re-read each
      change against this plan. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, each ruling. Commit
      `docs(plans): the handover exit plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues**, each with the landed sha (`gh issue close N --comment "Landed in <sha>: <one line>"`):
      - Close #661 (name both codes and the pairing that can lose programs), #646, #644, #660 and #648.
      - Close #655. Its comment says that `ClientApp::take_end` stays pinned by its unit tests.
      - #604: comment that (a), (b) and (c) landed, and that (d) describes intended behaviour; recommend closing it.
      - #659: comment that items 1 and 3 landed and why item 2 stays (two production 2 s bounds).
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, section by section:
      - the exit codes and pairings: ADR-0037, ADR-0055 and the two `main.rs` module docs;
      - the table's identity: `table.rs`'s docs;
      - the id room: `restore.rs`'s docs, in both crates.

      `git grep -n 2026-12-15-handover-exit`, de-link, delete the file, name the sha that holds it, and land.
- [ ] **Clean up:** remove the worktree and the `plan/handover-exit` branch. Report the ledger, the counts and the
      issues filed.

## Ledger of rulings

Base b34b8afd (code as at 9d1090dc: only plans landed between), rebased onto 50792b2f after vt-rulings landed; no file was
changed on both sides.

**Pre-flight.** The gate at the base: Passed: 6840, Failed: 0, Ignored: 41. Every cited line was current. The observer
search found no new reader of the server's exit code, and no script, service or desktop file reads it.

**Gates** (`scripts/check.sh`): 6840 at the base, 6846 after Task 1, 6852 after 2, 6859 after 3 and 4, 6877 after 5,
6892 after 6, 6898 after 7 and 8, 6934 rebased, 6945 after the final fixes; Failed: 0 each time.

**Beyond the tasks**, found by this branch's reviews in the code it changed, filed and fixed here: #669 (a stop during an
upgrade could bring its ended programs back), #671 (a stop between `Ready` and its handling left the new server running),
#674 (a terminal the old server closed during an upgrade that aborts was given back to it). Filed only: #670 (a server
started while a crashed one is undecided gets none of its terminals), since its fix changes when the keeper answers.

| Ruling | Why | Cost if wrong |
|---|---|---|
| The old server at `keeper/tests/takeover.rs:256` still exits 0 | Its upgrade was cancelled before it began, so it never handed over | One token |
| The server's commit comes before the keeper's (#661) | No commit in between reads a handover's 0 as a stop | Order only |
| `listen_at`'s blocking probe stays (#646) | It blocks past the deadline only with `somaxconn` below about 500 and a child stuck before `exec` for 10 s; the keeper's bound ends it. Documented at `bind_within` | A longer wait in such an upgrade |
| Task 4's break was fitted to each test | The named one turns one of the three table tests red | None |
| `ServerId` sorts by start, so exits due together are decided in start order | Pid order means nothing | Order of two decisions |
| #669: a clean exit in mid-upgrade lets the moved terminals go if the upgrade then fails | It follows from "a clean stop is always let go" | An older build's server exits 0 after handing over. Under this keeper its programs end if the upgrade then fails, in both orders of the exits; the pairing table accepted one |
| `LATE_ID_ROOM`'s docs say "normally", and name what is left | Saves failing through 65,536 ids, two slow starts in a row (the first crashing before its first save) or an unreadable layout file can still collide; the guard then closes the orphan | One program closed in a double fault |
| `Abort` is sent on an abort too, not only on a stop (#671) | The new server then fails at once with the reason | A pointless packet |
| The fresh-terminal test parks the link's writer once the kill is armed | Without that it passed 10 of 48 runs with the direct send broken; with it, 0 of 40 | A few `test-hooks` lines |
| `Connection::attach` is `#[doc(hidden)] pub` too (#655) | The test calls it | One more hidden name |
| The e2e servers wait 600 s for a handshake | With 2 s a slow run could be cut by that deadline and pass without testing the exit | None in production |
| #674 is fixed here, though the final review said to file it | Small, in these files, no owner decision | One table field |
| #674: the keeper answers a noted close of a terminal the old server had taken over with `Exited` at once | No outcome brings that exit to it later | One unneeded message |
| No permanent test pins the order of the two log lines of a failed upgrade | The keeper's log capture needs its own child process | The order can change back unnoticed |

**NOT MEASURED with real processes:** a stop in mid-upgrade (#669, #671) and #674. Each side is tested against a stand-in
or on the keeper's rig.
