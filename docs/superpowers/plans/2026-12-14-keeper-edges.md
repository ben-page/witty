# Keeper Edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** one item is left out for the owner: #431's last item, a layout saved at version 2 that makes an
older build refuse to save (triage D17). One owner ruling is narrowed: the keeper answers a `Close` with
`Exited { code: None }` only for a terminal taken over (decision 6). Keeper protocol 3 adds three messages: two the
owner chose (#439, #440) and one for #431's oversized `Held`.

**Goal:** The keeper and its starter handle their edge cases. A clean server exit after link loss is not restarted
(#429). An orphan that exits during a restart is recorded as ended, not offered again (#439). A large environment
still starts through the keeper (#440). Seven #431 keeper and starter items, two #604 items, and the flaky keeper log
test (#622) are fixed.

**Architecture:**
- jetty-protocol: `KEEPER_PROTO` 3 appends `StartServerEnv` (the environment in a memory file), `Ended` (an exit
  kept for the next server) and `HeldMore` (a `List` answer in parts).
- apps/keeper: the table lets go of what a cleanly exited server still owns, and keeps the last 64 orphan exits no
  server was told. The keeper answers a taken-over terminal's `Close` and waits for its lock. It closes inherited
  descriptors, and only its idle grace ends it.
- jetty-core and jetty-server: a restore ends the leaves the keeper reports ended, as a live exit would end them.
- apps/server: the starter sends the environment in a memory file and gives the keeper `keeper.log` as its stderr. It
  waits before a fallback start that could race the keeper's server. The link's backlog cap follows the descriptor
  limit.

**Tech Stack:** Rust 1.100, edition 2024; `rustix` 1.1.6 (`memfd_create`, `getrlimit`, already a jetty-platform
dependency), `postcard`, `crossbeam-channel`. No new dependency.

**Spec:** the issues, paraphrased:
- #429: after the link is lost, a clean exit leaves the server's terminals held, and the keeper restarts it
  (`apps/keeper/src/keeper/exits.rs:48-75` keeps no exit code past the starter's `ServerExited`). Wanted: release them.
- #439: an orphan that exits before any server took it over is dropped (`table.rs` `orphan_exited`). Wanted: keep its
  exit code, bounded (last 64), hand it over with the orphans in an appended message. The server records the terminal
  as ended, instead of offering its command again. Test: an orphan exits while no server runs, and the next server
  reports its code.
- #440: `StartServer` carries the whole environment in one 64 KiB packet. Over the cap the start falls back to a
  server without a keeper. Wanted: a memfd beside the packet. Pinned today by `a_start_the_keeper_cannot_take_falls_
  back_to_a_plain_start` (`apps/server/tests/keeper.rs`), which flips.
- #431 keeper and starter items (two others landed in 3c8a5ff7):
  - the starter respawns a keeper every 20 ms (`DAEMON_POLL`) for 2 s while a hung keeper holds `keeper.lock`
    (`daemon/keeper.rs:140-153`);
  - a keeper failing before `init_log` (`apps/keeper/src/main.rs:95-103`) writes to the null stderr the starter gave
    it (`daemon/keeper.rs:209-218`);
  - a `Held` over `KEEPER_MAX_PACKET` is dropped by the writer (`conn.rs` `write_loop`), and the peer waits;
  - `Gone` exits the keeper at once while a starter is before its `Hello` (`keeper.rs:309-314`);
  - a fallback after an unanswered start races the keeper's server (`daemon.rs` `start_in_background`);
  - inherited non-close-on-exec descriptors reach the keeper and every server;
  - an adopted `Close` gets no `Exited`, so the reader waits the full `EXIT_CODE_WAIT` (`keeper.rs:352-362`). The
    owner ruled: answer `Exited { code: None }`, and keep the 2 s wait only as a guard.
- #604: (e) size the link's `QUEUE_CAP` against `RLIMIT_NOFILE`; (f) an end-to-end `SIGKILL` right after a new tab.
- #622: `per_terminal_lines_are_not_logged_at_info` failed once in a gate. Find what it shares with concurrent tests.

**Found for #622 (verify in Task 0):** `tracing::subscriber::set_global_default` builds a `Dispatch` first.
`Dispatch::new` rebuilds every callsite's interest (`tracing-core-0.1.36/src/dispatcher.rs:472-481`), and only then
stores the global (`:323-327`). A callsite another test thread registers in that window computes its interest
against no subscriber: `DefaultCallsite::register` → `rebuild_callsite_interest` with `Rebuilder::JustOne` →
`get_default` (`callsite.rs:308-341`, `490-507`). It caches `never` for good. Other tests in the binary restart
servers, so they hit "restarted the server" (`exits.rs:147`), and the assertion that the log captured it fails. No
in-process fix closes the window.

**Already done (close or trim at landing):**
- #431's restore-panic and unbounded-queue items: landed in 3c8a5ff7 (its comment).
- #604 (d) is wrong as filed. After `MAX_RESTARTS` the keeper does not let the programs go: `server_exited` returns
  `Decision::Wait` (`table.rs:298-311`), and they stay held for the next server started (`the_fourth_crash_in_600_s_
  waits`). Trim it to that.

**Left in #604 (no task):**
- (a) The id collision. A correct fix needs a pid-checked `Close` and a refused-`Register` answer. That changes
  `TerminalKeeper::close` in every fake: a new design.
- (b) A late orphan in an upgrade that aborts. Its fix is in `router/takeover`, which upgrade-edges owns.
- (c) "Recovered" naming. It needs a persisted marker on a workspace: a layout format change.

**Binding:** `docs/engineering/standards.md` §1.2, §2, §3; ADR-0037 (revised here), ADR-0034, ADR-0011.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1. #429: what is a clean exit | Every exit leaving terminals restarts. | Exit code 0. After an upgrade's moves, what the server still owns is let go (logged with the count), and a clean exit is never restarted. Only `Stopped` and `HandedOver` exit 0 (`main.rs`). A panic exits 1. | Tracking "link lost" in the keeper: its `Gone` cannot tell a lost link from a crash's end. |
| 2. #439 keeper: what is kept | Dropped, logged. | `(terminal, code)` for an orphan exiting with no running owner. Also `None` for one the retain drops as already ended. Last 64 (`MAX_ENDED`). Sent as `Ended` items before `OrphansDone`, then cleared. Kept exits make the table non-empty and count as a reason to restart a crashed server. `SIGTERM`'s release clears them. | Without the restart rule, a crash whose programs all ended lets the keeper exit, and the next server offers every command again. |
| 3. #439 server: what "ended" means | A fresh shell holding the finished command. | The leaf is restored, then ended as `terminal_exited` ends a live one: out of its layout, into Recently closed, its command not offered. Each code is logged at `info`. An `Ended` after the take's wait is logged and dropped. | A new "ended" pane: a UI design. |
| 4. #440 transport | Whole env in the packet. | A v3 keeper always gets `StartServerEnv { exe, args, log }`, the env postcard-encoded in a close-on-exec memfd (cap `KEEPER_MAX_ENV` = 16 MiB). A v2 keeper gets `StartServer` as today. A memfd that cannot be made falls back to `StartServer`. | Raising the packet cap moves the cliff (the socket buffer, ~208 KiB), and an older keeper refuses the bigger packet all the same. |
| 5. #431 oversized `Held` | Dropped; the peer waits. | v3 peer: `HeldMore` parts of `HELD_PER_PACKET` = 2048, then a final `Held`. v2 peer: one `Held` cut to 2048, with a `warn`. | Cutting for v3 too: the upgrade dialog misses terminals past 2048. |
| 6. #431 `Close` answer | None. | `Exited { code: None }` only for a terminal whose parent is not the closing server (taken over). A server reaps its own children's codes, so no reader waits for those. | Every `Close`: one more message per tab closed, read by nobody. |
| 7. #431 `Gone` | Exits at once with no welcomed connection. | No exit on `Gone`. `IDLE_GRACE` (6 s after the last event) ends an empty keeper, as its doc says. | Checking `open` instead: a connection still in the listen queue or the event channel finds the keeper gone. |
| 8. #431 respawn loop | A keeper finding the lock held exits 0 at once, and the starter spawns another each 20 ms. | The keeper waits up to `KEEPER_LOCK_WAIT` = 2 s for the lock (covers an exiting keeper's 1 s `EXIT_FLUSH`). The starter is unchanged: one spawn per start. | Starter backoff still spawns per tick. A starter probing the lock races the keeper it starts. |
| 9. #431 `keeper.log` | stderr is `/dev/null`. | The starter opens `<state>/keeper.log` (append, 0600) as the keeper's stdout and stderr. `init_log` then redirects as today. If the open fails, null. | A pipe to the starter: lost once the starter returns, and `eprintln!` panics on a closed pipe. |
| 10. #431 fallback race | After a sent start goes unanswered, a plain start at once. | New `KeeperStartError::Unanswered`. The starter waits until the start's deadline for a server to answer, and starts plain only if none does. | Two servers race for the state lock, and the user reads "another server uses the state folder". |
| 11. #431 inherited fds | Inherited. | The keeper's first statement closes every descriptor above 2, read from `/proc/self/fd`. Nothing is open yet to keep. | Marking them close-on-exec: the long-lived keeper still holds a caller's pipe open. |
| 12. #604 (e) cap | `QUEUE_CAP` = 1024. | `clamp(soft NOFILE / 8, 16, 1024)`, unlimited → 1024: a backlog of `Register`s holds at most a quarter of the limit. | 1024 with soft 1024: the backlog alone can exhaust descriptors. |
| 13. #622 | Global subscriber in a shared test process. | The test re-runs its own binary on one test (`--exact … --test-threads=1`), so no other thread registers callsites. | Retries hide the race. A separate integration binary duplicates the rig. |

## Global Constraints

- Worktree: `scripts/new-worktree.sh keeper-edges`, then work in `~/Solutions/jetty-keeper-edges` (absolute paths or
  `cd`). Never the EnterWorktree tool. Never commit on `main`.
- TDD. Show every new test failing once against the break its task names, then revert the break.
- Gate: `scripts/check.sh` green before every commit, with counts ("Passed: N, Failed: 0"). It takes up to an hour
  here. Between commits, the touched crates' `cargo test -p <pkg>`, clippy, fmt and doc may stand in. Each task's end
  and `land.sh` run the full gate. Keeper unit tests are lib tests (`-p jetty-keeper-app --lib`). The server link's
  tests are in the bin (`-p jetty-server-app --bin jetty-server keeper::`).
- Conventional Commits scoped by crate (`jetty-protocol`, `jetty-platform`, `jetty-core`, `jetty-server`,
  `apps/keeper`, `apps/server`, `apps/client`). Stage by path. Each carries `Refs #N`.
- No `unwrap`/`expect` outside tests; no sleep as synchronisation in tests (`poll`, `exit_within`, `wait_readable`
  with `LIVENESS` are the waits); nothing blocks the router thread or a PTY loop.
- Shared files, edited append-only: `crates/jetty-platform/src/{lib.rs,unix.rs}`, `crates/jetty-core/src/lib.rs`,
  `crates/jetty-server/src/lib.rs`, `crates/jetty-server/src/router.rs` (one field beside `orphans_whole`),
  `router/test_support.rs`. `crates/jetty-server/tests/{upgrade.rs,upgrade_new.rs}` get one `ended: Vec::new()` line
  each (Task 6). `apps/server/tests/support/mod.rs` gets one `mod` line (Task 8).
- **Untouched:** `git diff main...HEAD -- crates/jetty-server/src/router/takeover crates/jetty-server/src/router/launch.rs
  crates/jetty-server/src/router/reattach.rs crates/jetty-server/src/router/query.rs crates/jetty-protocol/src/messages
  crates/jetty-protocol/src/caps.rs crates/jetty-protocol/src/version.rs crates/jetty-platform/src/x11 crates/jetty-ui
  crates/jetty-config crates/jetty-term crates/jetty-pty apps/server/tests/upgrade.rs apps/server/tests/support/upgrade
  apps/server/tests/support/upgrade.rs docs/adr/0055*` prints nothing at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it at the end of this file as
  "## Ledger of rulings".

## Review Focus

1. **A crash that exits 0** would now end its programs. Task 0 greps every `exit(0)` and `ExitCode::SUCCESS` path in
   apps/server. The existing `a_router_panic_keeps_running_programs` must stay green (a panic exits 1).
2. **Mixed versions.** A v2 keeper with a v3 starter (plain start), and a v3 keeper with a v2 server (no `Ended`, a
   cut `Held`). Tasks 3, 4a and 7 test each.
3. **The memfd's offset.** A descriptor passed over `SCM_RIGHTS` shares the starter's file offset, which the write left
   at the end. The keeper must read at offset 0 (Task 3's test).
4. **Ended next to adopted, scratch, or the last leaf** of a workspace (Task 5's adversarial cases).
5. **Two starters at first start** each spawn a keeper. The loser waits up to 2 s for the lock, then exits 0. This is
   NOT MEASURED end to end; Task 4b pins the wait alone.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop unless green. Record the counts in the ledger.
- [ ] `git log --oneline f40bc55b..main -- apps/keeper apps/server apps/client crates/jetty-protocol/src/keeper.rs
      crates/jetty-protocol/tests/keeper.rs crates/jetty-platform/src/unix crates/jetty-core/src/lifecycle
      crates/jetty-server/src/keeper.rs crates/jetty-server/src/router crates/jetty-server/tests docs/adr/0037*`.
      Read each change; adjust tasks with a ruling.
- [ ] Re-locate every cite above with `grep -n`: `fn on_exit`, `struct Reaped`, `fn server_exited`,
      `fn orphan_exited`, `fn is_empty`, `Event::Gone`, `ToKeeper::Close`, `ToKeeper::List`, `let from_server`,
      `lock_file(&lock_path`, `fn spawn_keeper`, `fn ensure_keeper`, `fn start_in_background`, `fn held_of`,
      `TakenOrphans {`, `orphans_whole`.
- [ ] Review Focus 1: `grep -rn 'exit(0)\|ExitCode::SUCCESS' apps/server/src`. Each one must be a path with every
      terminal closed or handed over; record them.
- [ ] Confirm #622's cause in the pinned `tracing-core` (`grep -A3 'name = "tracing-core"' Cargo.lock`) at the lines
      cited, and `grep -rn set_global_default apps crates`: no other test sets one.
- [ ] `grep -rn close_range crates apps` finds nothing (no helper exists). Confirm `rustix::process::getrlimit` and
      `MemfdFlags::CLOEXEC` at the pinned rustix.

## Task 1: apps/keeper splits, and the log test runs alone (#622)

- **Files:** `apps/keeper/src/keeper.rs` (505 lines) → move `register`, the `Close`/`TakeOrphans`/`List` arm bodies
  and `send_copies` to a new `keeper/terminals.rs`. `keeper/tests.rs` (519) → the SIGTERM tests to
  `keeper/tests/exits.rs`, the log test to a new `keeper/tests/logs.rs`. `table/tests.rs` (495) → `two_servers` and
  every test from it on to `table/tests/upgrade.rs`. `apps/keeper/tests/keeper.rs` (580) → `Sandbox`, `send`, `recv*`,
  `exit_*`, `WELCOME` to `tests/support/mod.rs`. `stand_in_server` stays in `keeper.rs`: the keeper re-runs that
  binary by the test's name.
- **Moves:** names and assertions unchanged. Equal counts before and after for `cargo test -p jetty-keeper-app --lib`
  and `--test keeper`. One commit: `refactor(apps/keeper): split the keeper's files before they grow` (`Refs #431`).
- **#622, `keeper/tests/logs.rs`:**
  - `per_terminal_log_lines_alone`, `#[ignore = "run alone by per_terminal_lines_are_not_logged_at_info"]`. It returns
    at once unless `JETTY_TEST_LOG_ALONE` is set. It holds today's scenario and assertions, then prints
    `log levels: checked`.
  - `per_terminal_lines_are_not_logged_at_info` runs `std::env::current_exe()` with `<path> --exact --ignored
    --test-threads=1 --nocapture` and the variable set. The path is found by `cargo test -p jetty-keeper-app --lib --
    --list | grep alone`. It asserts success and the marker on stdout, and shows the child's output on failure.
  - Module doc: why it runs alone (the tracing-core window, cited by function name, not line).
  - Breaks: the child skips the scenario (no marker); the child never sets the subscriber (its "captured" assertion).
- [ ] Commit `test(apps/keeper): the log level test runs alone, so no thread caches a callsite as never` (`Refs #622`).

## Task 2: Platform helpers (jetty-platform)

- **Files:** `unix/memfd.rs`, a new `unix/fds.rs`, `unix.rs` and `lib.rs` (append).
- **Interfaces:**
  - `pub fn memfd_of(bytes: &[u8]) -> io::Result<OwnedFd>`: a close-on-exec memory file holding `bytes`.
  - `pub fn close_inherited_fds() -> io::Result<usize>` (Linux). It collects the numbers in `/proc/self/fd` first,
    then closes each one above 2 (one `unsafe` close with `// SAFETY:`), and returns how many it closed. Its doc: call
    it first in `main`, before any thread or open; the listing's own descriptor is closed already and gives `EBADF`,
    which is ignored. The pure filter is `fn inherited(names: impl Iterator<Item = OsString>) -> Vec<i32>`.
  - `pub fn open_file_limit() -> Option<u64>`: the soft `RLIMIT_NOFILE`, `None` when unlimited.
- **Tests:** `memfd_of` round-trips through `read_at(…, 0)`, and a child that `exec`s does not inherit it (its
  `FD_CLOEXEC` bit is set). `inherited(["0","1","2","3","17","x"])` → `[3, 17]`. `open_file_limit()` is `None` or ≥ 3.
  Break: `memfd_of` without `CLOEXEC`.
- [ ] Commit `feat(jetty-platform): a private memory file, closing inherited descriptors, the descriptor limit`
      (`Refs #440 #431 #604`).

## Task 3: Keeper protocol 3 (jetty-protocol + apps/keeper + apps/client)

- **Files:** `crates/jetty-protocol/src/keeper.rs`, `tests/keeper.rs`. `apps/keeper/src/{lib.rs,keeper.rs,
  keeper/terminals.rs,os.rs}`, its tests. `apps/client/src/upgrade_port.rs`: first move its inline tests (423-line
  file) to `upgrade_port/tests.rs`, a pure move.
- **Interfaces (protocol):** `KEEPER_PROTO = 3`. Appended:
  - `ToKeeper::StartServerEnv { exe, args, log }`: 1 fd, starter only;
  - `FromKeeper::Ended { terminal: TerminalId, code: Option<i32> }`: 0 fds;
  - `FromKeeper::HeldMore { terminals: Vec<HeldTerminal> }`: 0 fds.

  All three have `since` 3. Also `pub const HELD_PER_PACKET: usize = 2048` and `pub const KEEPER_MAX_ENV: usize = 16 <<
  20`. `pub fn encode_env(&[(Vec<u8>, Vec<u8>)]) -> Result<Vec<u8>, KeeperError>` and `pub fn decode_env(&[u8]) ->
  Result<Vec<(Vec<u8>, Vec<u8>)>, KeeperError>` are refused over `KEEPER_MAX_ENV`, with an error naming that cap.
- **Interfaces (keeper):**
  - `allows`: `StartServerEnv` for a starter only.
  - `on_msg`: `StartServerEnv` joins the non-server list in `from_server`, beside `StartServer`.
  - New seam `Keeper::read_env: fn(OwnedFd) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>>`, set to `os::read_env` in `new`
    as `pair` is set. `os::read_env` reads at offset 0 up to the file's length, refuses past `KEEPER_MAX_ENV` before
    reading, and decodes. `Ok` → `start_server` as today. `Err` → `StartFailed { text }` naming the environment, then
    `exit_if_empty`.
  - `fn held_parts(held: Vec<HeldTerminal>, per: usize, proto: u32) -> Vec<FromKeeper>`. Proto ≥ 3: `HeldMore` parts
    of `per`, then a final `Held`, which may be empty. Below 3: one `Held` of the first `per` (a `warn` if cut).
    `List` sends each part.
- **Client:** `held_of` extends on `HeldMore` and keeps reading; `Held` extends and ends.
- **Tests:**
  - protocol: the frozen hello bytes still pass; the version test moves to 3; the all-messages lists, fd counts, names
    and `since` cover the new variants; `HELD_PER_PACKET` entries at `u64::MAX`/`u32::MAX` encode under
    `KEEPER_MAX_PACKET` as `Held` and as `HeldMore`; `encode_env` round-trips 100 KiB and refuses past the cap.
  - keeper (the rig; let `FakeProcs` record each spawn's env): `a_starter_starts_a_server_with_an_environment_in_a_file`
    (a fake `read_env` → spawned with that env, and `Started`). Adversarial: `read_env` fails → `StartFailed`, nothing
    spawned; a server-role `StartServerEnv` closes the connection. Without the `from_server` entry the first test fails.
  - `os::read_env`: a `memfd_of` file written past its start → read whole from offset 0; `set_len(KEEPER_MAX_ENV + 1)`
    → `InvalidData` without reading it; garbage → `InvalidData`.
  - `held_parts` (per 2): 5 entries, v3 → `[HeldMore(2), HeldMore(2), Held(1)]`; 4 → `[HeldMore(2), Held(2)]`; 0 →
    `[Held([])]`; v2 with 5 → `[Held(first 2)]`. Client: `[HeldMore(a), Held(b)]` folds to both.
  - Breaks: `os::read_env` reads from the current offset; `held_parts` sends every part as `Held`.
- [ ] Commits: one for the protocol and the keeper together, since `allows` and `on_msg` match every variant and the
      gate runs per commit: `feat(jetty-protocol): keeper protocol 3, with the keeper's start from a file and its list
      in parts` (`Refs #439 #440 #431`). Then `feat(apps/client): the upgrade dialog reads a list in parts`
      (`Refs #431`).

## Task 4a: Clean exits let go, orphan exits are kept (apps/keeper table and exits, #429 #439)

- **Files:** `apps/keeper/src/table.rs`, `keeper/exits.rs`, `keeper/terminals.rs` (`TakeOrphans`), a new
  `table/tests/ends.rs`, `keeper/tests/exits.rs`, `table/tests.rs`. Flip `an_orphan_exiting_before_takeover_is_dropped`.
- **Interfaces:**
  - `pub enum ServerEnd { Clean, Crashed }`; `Reaped` gains `end`; `on_exit` derives it (`Code(0)` → `Clean`).
  - `server_exited(server, now, ended, end)`, in this order:
    1. the upgrade moves;
    2. orphaned flags;
    3. `Clean`: drop every entry `server` still owns;
    4. the retain, which records `(terminal, None)` for each orphan it drops;
    5. `release_if_stopped`, which also clears the kept exits;
    6. a `Clean` exit returns `Exit` or `Wait`, never `Restart`. Otherwise restart when orphans or kept exits remain,
       no server runs, restarts are on and the budget has room.
  - `orphan_exited(pid, code)` keeps `(terminal, code)` when no running server owns the orphan. `MAX_ENDED = 64`,
    oldest dropped first. `pub fn take_ended(&mut self) -> Vec<(TerminalId, Option<i32>)>` drains them.
    `is_empty` also needs no kept exits.
  - `TakeOrphans`: the `Orphan` items, then an `Ended` for each kept exit, then `OrphansDone`.
- **Tests (`table/tests/ends.rs`, rig tests in `keeper/tests/exits.rs`):**
  - `a_clean_exit_lets_go_of_what_its_server_still_held`: `Exit`, and `held()` is empty. Adversarial: the old server
    mid-upgrade → its terminals now the new one's, none let go; another dead server's orphans → kept (`Wait`); kept
    exits present → still no `Restart`; `Crashed` → `Restart`, as `a_server_exit_with_terminals_held_restarts_it`.
  - `an_orphan_exit_before_takeover_is_kept_for_the_next_server`: `take_ended() == [(1, Some(4))]`, then empty.
    Adversarial: the 65th drops the first; an orphan the retain drops → `(t, None)`; `stop_restarts` with no server
    clears them and the table is empty; a crash whose only terminal had already ended → `Restart`.
  - Rig: `ChildExit::Code(0)` with a terminal held → one spawn only, and `Program::hung_up()`. A restarted server's
    `TakeOrphans` answers `[Orphan…, Ended{1, Some(4)}, OrphansDone]` in that order.
  - Breaks: ignore `end`; `orphan_exited` drops the exit.
- [ ] Revise ADR-0037 per `docs/rules/process/docs-and-rules.md`: "A server that dies is replaced at once" (not after
      a clean exit), "It reaps orphans and reports their exits" (kept for the next server), "It exits when …" (and
      keeps no exit). Status `; revised <date> (#429, #439)`, plus `## Revisions` entries.
- [ ] Commit `fix(apps/keeper): a clean exit is not restarted, and an orphan's exit waits for the next server`
      (`Refs #429 #439`).

## Task 4b: Keeper connections and start (apps/keeper, #431)

- **Files:** `keeper.rs` (`Gone`), `keeper/terminals.rs` (`Close`), `table.rs` (`close` also says whether the
  terminal was taken over: its parent is not `server`), `main.rs`, `tests/start.rs` (new), the rig tests.
- **Requirements:**
  - `Close` of a terminal taken over answers `Exited { terminal, code: None }`.
  - `Gone` no longer exits.
  - `main`: `close_inherited_fds()` is its first statement, its count logged once the log is up.
    `KEEPER_LOCK_WAIT = 2 s` replaces `Duration::ZERO`.
  - `main.rs`'s module doc covers: the lock wait; the clean exit; kept exits; the idle grace after the last
    connection; the closed descriptors; `StartServerEnv`; the `Held` parts.
- **Tests:**
  - rig:
    - `closing_a_terminal_taken_over_answers_its_exit_at_once` (state from `crashed_with_two_terminals`); its program
      exiting later sends no second `Exited`. Adversarial: the closing server's own registered terminal → no `Exited`;
      another server's terminal → nothing, and nothing closed.
    - `a_starter_before_its_hello_keeps_the_keeper`: starter A welcomed, connection 2 only `Accepted`, A `Gone` →
      `Flow::Go`. Update each rig test that expected `Exit` on `Gone`.
  - `tests/start.rs`:
    - `a_keeper_closes_the_descriptors_its_starter_left_open`: a `text_memfd` (inheritable) open in the test; no
      `/proc/<keeper>/fd` link reads `/memfd:jetty-text (deleted)` once it listens;
    - `a_second_keeper_waits_for_the_lock_then_exits`: the test holds `keeper.lock` → exit 0, after at least
      `KEEPER_LOCK_WAIT / 2`;
    - `a_keeper_started_as_the_lock_frees_runs`: hold the lock, spawn, drop the lock → it listens.
    - Rework `a_second_keeper_exits_at_once` to match.
  - Breaks: no `Exited` answer; `Gone` exits; `close_inherited_fds` skipped; the lock wait back to zero.
- [ ] Commit `fix(apps/keeper): answer an adopted close, wait out the idle grace and the lock, close inherited
      descriptors` (`Refs #431`).

## Task 5: A restore ends what ended during the restart (jetty-core, #439)

- **Files:** `crates/jetty-core/src/lifecycle/restore.rs`, `lib.rs` (re-export), a new `restore/tests/ended.rs` (the
  existing `adopt.rs` is 561 lines).
- **Interfaces:** `pub struct Taken<'a> { pub adopted: &'a [TerminalId], pub ended: &'a [TerminalId], pub reserving:
  bool }`. `pub fn restore_taken(&mut self, saved, taken: &Taken<'_>, resume, now_unix) -> Vec<Effect>`.
  - `restore` and `restore_reserving` delegate to it with `ended: &[]`, unchanged.
  - A leaf whose saved id is in `ended` and not adopted gets its info inserted as `adopt_terminal` does, with no
    spawn, adopt or held command.
  - After `recover`, those ids go through `end_terminals(&ids, now_unix, false)`.
- **Tests:** layouts from the builders `restore/tests.rs` and `adopt.rs` use.
  - `an_ended_leaf_is_recorded_closed_not_offered`: leaves 5 (shell) and 6 (`running: Some("make")`), `ended: [6]`.
    Expect: the tab holds only 5's fresh shell; 6 is not live; no `SpawnTerminal { id: 6, .. }`; no terminal holds
    "make"; Recently closed's newest is 6's folder; `PersistRecentlyClosed` is among the effects.
  - Adversarial: 6 both adopted and ended → adopted; an ended id no leaf names → the same as `restore`; an ended
    scratch → `scratch: None`; an ended sole leaf of a workspace → that workspace is not live, its record kept;
    `reserving: true` → the other shells still get new ids.
  - Break: ignore `ended`.
- [ ] Commit `feat(jetty-core): a restore records the terminals that ended during a restart as closed` (`Refs #439`).

## Task 6: The server takes the ended exits (jetty-server + apps/server, #439)

- **Files:**
  - `crates/jetty-server/src/keeper.rs`: `pub struct EndedOrphan { pub id: TerminalId, pub code: Option<i32> }`, and
    `TakenOrphans.ended: Vec<EndedOrphan>`;
  - `lib.rs`;
  - `router.rs`: field `ended_at_start` beside `orphans_whole`;
  - `router/terminals.rs`: `take_orphans` hands them up;
  - `router/restore.rs`: `restore_layouts` calls `restore_taken`, logging each code at `info`;
  - every `TakenOrphans {` literal (Task 0's grep);
  - `test_support.rs`: append `orphan_keeper_ending(cfg, ids, ended)`;
  - `tests/takeover/{main,support}.rs`;
  - `apps/server/src/keeper/{read.rs,take.rs}`: `OrphanNews::Ended` while taking; logged and dropped after a take;
    dropped by `stop_taking`.
- **Tests:**
  - `tests/takeover`, `a_terminal_that_ended_during_the_restart_is_recorded_not_offered`: `OrphanKeeper` hands `[5]`
    and ended `[(6, Some(3))]`, the saved leaf 6 holding `running: Some("make")`. Expect: 6 is in no workspace;
    `held_of` offers "make" nowhere; the spawner started no shell for 6's place; 5 is adopted.
  - `apps/server/src/keeper/tests/take.rs` (a new file if it would pass ~400): a fake keeper answers `[Orphan 9,
    Ended{6, Some(3)}, OrphansDone]` → `TakenOrphans { orphans: [9], ended: [6 → Some(3)], whole: true }`. An `Ended`
    after the take returned reaches nothing and closes nothing.
  - Break: the reader drops `Ended`.
- [ ] Commit `feat(jetty-server): terminals that ended during a restart are recorded, not offered again`
      (`Refs #439`).

## Task 7: The starter and the link (apps/server, #440 #431 #604)

- **Files:**
  - `daemon/keeper.rs` (first move its inline tests to `daemon/keeper/tests.rs`);
  - `daemon/keeper/take_over.rs` (the same start request);
  - `daemon.rs` (`start_in_background`);
  - `keeper.rs` plus a new `keeper/cap.rs`;
  - `tests/keeper.rs` (one test rewritten in place).
- **Interfaces:**
  - `ensure_keeper` returns `(SeqStream, u32)`, the proto from `Welcome`.
  - `fn start_request(proto, exe, args, env, log) -> anyhow::Result<(ToKeeper, Vec<OwnedFd>)>` (decision 4); both
    starters send it with its fds.
  - `KeeperStartError::Unanswered(anyhow::Error)`: an error after the start was sent.
  - `fn answered_by(socket: &Path, deadline: Instant) -> bool`: `wait_for_start` with no exit to watch.
    `start_in_background` returns `Answers` if it holds; otherwise the warning and `start_plain`.
  - `spawn_keeper_at(program: &Path, log: &Path)` (decision 9).
  - `cap::queue_cap(limit: Option<u64>) -> usize` (decision 12); `connect` passes `queue_cap(open_file_limit())`.
- **Tests:**
  - `start_request`: v3 → `StartServerEnv` plus one fd whose bytes at offset 0 `decode_env` to the env; v2 →
    `StartServer` with no fds.
  - A fake keeper at `keeper_socket_in(tmp)` welcomes with 3, reads the start, and closes → `Unanswered`. It answers
    `StartFailed` → `Failed`. A fake that never welcomes would spawn a real keeper, so none is used.
  - `answered_by`: a listener at the path → `true`; none and a past deadline → `false`.
  - `spawn_keeper_at` with a script in a tempdir that writes to stderr and exits 3 → the line is in the log. A
    directory as the log → it still spawns.
  - `queue_cap`: `None` → 1024; 1024 → 128; 64 → 16; `u64::MAX` → 1024.
  - e2e: `a_start_the_keeper_cannot_take_falls_back_to_a_plain_start` becomes
    `a_large_environment_still_starts_through_the_keeper`. With a 70 KiB `JETTY_TEST_BIG`:
    - no stderr line;
    - the server's parent is the keeper, and its cmdline has `--keeper`;
    - `/proc/<server>/environ` holds the variable.
  - Breaks: v3 sends `StartServer` (the e2e fails on "byte cap"); `Unanswered` treated as `NoKeeper`.
- [ ] Commits: `feat(apps/server): the starter sends its environment in a memory file` (`Refs #440`);
      `fix(apps/server): a keeper log from the start, and no fallback race` (`Refs #431`);
      `fix(apps/server): the keeper link's backlog follows the descriptor limit` (`Refs #604`).

## Task 8: A tab killed at once survives (apps/server e2e, #604 f)

- **Files:** `apps/server/tests/keeper.rs` (908 lines) → move the helpers (`Window`, `Started`, `start*`,
  `first_terminal`, `reattach`, `shell_of`, `same_shell`, `leaves`, `shows`, `poll*`, `server_log`, `pid_in`,
  `parent_of`, `cmdline`, `children_of`, `child_named`) to `tests/support/keeper.rs`, wired as `support/upgrade.rs`
  is. Move the crash tests (`a_killed_server_is_replaced…` onward) to `tests/crash.rs`. Pure moves, equal counts.
- **Test (`crash.rs`):** `a_tab_killed_the_moment_it_shows_is_taken_over`. `first_terminal`, then `NewTab`, then
  `window.workspace(|w| w.tabs.len() == 2)`, then `crash_server` at once. After `reattach` on the new tab's id:
  - it is in tab 1 of the same workspace, not a "Recovered" one;
  - `shell_of` on it gives a pid whose parent is the keeper, not the new server.

  Break: `Queue::send` always queues; the test then fails often but not every run. Record how many runs it fails in
  the ledger.
- [ ] Commits: `refactor(apps/server): the keeper tests' helpers and crash tests in their own files`;
      `test(apps/server): a tab killed as it shows is taken over` (`Refs #604`).

## Task 9: Close the plan

- [ ] **Follow-ups:** do each closely related item the work or its reviews turn up (no owner decision, about half a
      day or less, in this plan's files). File the rest as issues with a recommendation.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --` over this
      plan's paths; re-read each change, especially `crates/jetty-server/tests/upgrade*.rs` and `router.rs`. Rebuild.
- [ ] **Gate:** `scripts/check.sh` with every count, and the untouched check. Write "## Ledger of rulings" here (base
      sha, Task 0's answers, each ruling). Commit `docs(plans): the keeper edges plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:**
  - `gh issue close` #429, #439, #440, #622 with `"Landed in <sha>: <decision line>"`.
  - #431: file the downgrade item as its own issue (owner ruling D17), then close #431, naming the seven items
    landed here and the two from 3c8a5ff7.
  - #604: comment that (e) and (f) landed, (d) is corrected (evidence above), and (a)(b)(c) are left with the reasons
    above. Trim its checklist.
  - #432: comment that its global-subscriber item landed with #622.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, section by section. What shipped goes to
      ADR-0037, the module docs and the keeper's `main.rs` doc. Residuals go to issues. Name the sha that holds it.
- [ ] **Clean up:** remove the worktree and the `plan/keeper-edges` branch. Report the ledger, the counts, and Review
      Focus 5 as NOT MEASURED.

## Ledger of rulings

- Base: d861e86b; rebased onto 332015a2 (window-connection's retirement) before the final review, cleanly.
- Task 0: gate at base green on its second run (cargo Passed: 6586, Failed: 0, Ignored: 40; scripts Passed: 299,
  Failed: 0); the first stopped on the known #592 flake (passed 3/3 alone). Every cite re-located. Exit 0 in apps/server:
  only `Served::Stopped` (`serve_exit`) and `Served::HandedOver` (`exit(0)`); `Aborted`, errors and panics are non-zero.
  #622's cause confirmed in tracing-core 0.1.36 (`Dispatch::new` registers callsites before `set_global_default` stores
  the global). rustix 1.1.6 has `memfd_create`/`MemfdFlags::CLOEXEC` and `getrlimit`. The keeper's `Outbox::send` already
  drops a message newer than the peer's protocol.
- A v2 server's `TakeOrphans` drains the kept exits it cannot be told, logged at info (cost if wrong: it offers ended
  commands again, as before).
- A restore ends ended leaves with every effect a live exit gives, `ServerMayExit` included; the router ignores it
  until its first client (cost if wrong: none seen; pinned by a router test).
- The full gate ran at task-group ends (12a3387a, 73a9cc97 after the rebase, c5caad8e after the final fix wave), not
  after every task; touched-crate tests, clippy, fmt and doc stood in between (cost if wrong: a break found up to three
  tasks late).
- Task 1: the #622 child re-run made sibling tests flaky (18/60 at its head, 0/60 at base): a fork holds every open
  pipe until its exec. The rig's `hung_up` now waits for the hangup (bounded) and `held` checks at once.
- Task 5 ran before Tasks 4a/4b, and Task 7 before 4b and 6 (no shared files).
- Task 5: an ended agent leaf keeps its session in Recently closed (as a live exit does). An ended last tab leaf retires
  its workspace with its scratch, as a live exit does, even an adopted scratch (cost if wrong: a scratch program that
  outlived the crash ends with its workspace); an ended scratch is ended first, so no stray kill.
- Task 4a: decision 1's "exit 0 is clean" failed the #512 test: the old server exits 0 via `HandedOver`, and a failed
  upgrade can give its terminals back first. A server a failed upgrade gave terminals back to ends as a crash even with
  code 0 (cost if wrong: such a server that later stops cleanly after losing its link is restarted; #661 recommends a
  distinct exit code instead).
- Task 4b: a `Gone` that completes a server's deferred exit decision may still end the keeper when that decision is to
  exit; only the "last connection gone" exit is removed.
- Task 8: the plan's assertion "in tab 1 of the same workspace, not Recovered" was wrong: layouts save `SAVE_DELAY`
  (1 s) after a change, so a tab killed at once is unsaved and goes to "Recovered". The test accepts either place and
  asserts the shell's parent is the keeper. The plan's break (`Queue::send` always queues) failed it 0/20 runs: the
  writer thread sends within microseconds. It was shown failing with the register skipped (3/3) instead; the direct
  send stays pinned by the link's unit tests (#659).
- Final review: one Important (ADR-0050 still described the 64 KiB fallback). Its fix wave (73a9cc97..c5caad8e) also
  took: `Close` treats an orphaned terminal as taken over whatever the closer's pid; a test of the starter waiting for an
  unanswered start; the memory file's error named when the fallback packet is over the cap; one memory-file helper;
  the over-cap test pinned to the early refusal; `held_parts` guarded against a zero part size; doc wraps and wording.
- Filed: #658 (#431's downgrade item), #659 (keeper end-to-end gaps), #660 (server identity by pid alone), #661
  (`HandedOver`'s exit code).
- Gate at c5caad8e: cargo Passed: 6675, Failed: 0, Ignored: 41; scripts Passed: 299, Failed: 0; deny ok. Untouched
  check: empty.
- Review Focus 5 (two starters at first start, end to end): NOT MEASURED (#659).
