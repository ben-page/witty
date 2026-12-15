# Window Connection Edges Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none blocking. One reading to confirm at landing: #339 follows triage D2, and this plan reads "once
the old socket is gone" as "a connect finds no socket file". So a window cut by a cleanly exiting server starts a new
one at once, not after the 20 s `Never` wait (decision table, row 4). #85 adds one wire message and bumps
`PROTO_VERSION` (v1 is a private rc: no compatibility machinery). No new dependency, no ADR change.

**Goal:** The window's connection survives its edges. The reader blocks instead of waking every 100 ms (#415). A
window flushes its last messages before it exits (#127). A double New Window in an empty window creates one workspace
(#129). A window cut before `Welcome` by a server that exited starts a new one (#339). A launch queued just before
another window's Quit All opens no stray client (#85).

**Architecture:**
- jetty-ui `conn`:
  - `RecvHalf::recv` blocks. `Close` wakes it, and nothing polls.
  - Each item on the writer's queue is a message or a flush marker the writer acknowledges, so
    `Connection::flush(bound)` waits until everything queued before it is written.
  - The connection keeps the server's new `ServerMsg::Exiting` as a flag: `Connection::server_exiting()`.
  - `connect_or_start_at` gains `ServerStart::IfSocketGone`.
- jetty-ui `app`:
  - `exit_within` flushes the connection.
  - `take_end`'s pre-`Welcome` retry uses `IfSocketGone`.
  - An empty window holds a pending attach until the server's `Synced` for the `Sync` sent right behind it.
  - The exit flush of window launches is skipped once the server said `Exiting`.
- jetty-protocol: an appended `ServerMsg::Exiting`; a `PROTO_VERSION` bump.
- jetty-server: at the exit decision (`stop_listening`), the router tells every window and empty window `Exiting`,
  once, before it closes any. The tray helper is not told.

**Tech Stack:** Rust 1.100, edition 2024; `crossbeam-channel`. No new dependency.

**Spec:** the issues, paraphrased.
- #415: `conn/threads.rs` reads with `recv_timeout(POLL)`, where `POLL` is 100 ms. `SocketRx` sets the read timeout
  on every call (`conn/transport.rs`). Design, from the issue:
  - `recv()` blocks; end of stream, including after `close`, is `UnexpectedEof`;
  - `close()` wakes a blocked `recv`;
  - `POLL` goes, the handshake's wait included;
  - the socket sets no read timeout;
  - the read loop checks `stop` after each message, and on an error after `stop` returns without changing the state.

  Tests: `close_wakes_a_blocked_reader`, and the fakes converted to the blocking `recv`. The idle number is owner-run.
- #127: a window that sends `Reveal` or `Detach` and then closes relies on the writer thread flushing before the
  process exits. Flush the writer, with a bounded wait, and test it.
- #129: in a window with no workspace, New Window pressed twice before the first view arrives sends two
  `SwitchWorkspace { NewWorkspace }`. Guard on the pending attach, and test the double press.
- #339: a server that is exiting sends no `Welcome`, so a window it accepted sees end-of-file and shows "The Jetty
  server stopped." Treat end-of-file before `Welcome` as "no server yet" and connect-or-start again.
- #85: `WindowClosed` cannot tell Quit All from an ordinary close. So a window launch queued less than 300 ms
  (`TOKEN_WAIT`) before another window's Quit All is opened on exit, and starts a stray client and server. It needs a
  wire change.

**Already done (close or trim at landing):**
- #339, its upgrade half. ac91fdcb retries a pre-`Welcome` cut once with `ServerStart::Never`
  (`app/connection.rs:269-291`, `take_end`), pinned by
  `a_connection_that_ends_before_welcome_is_tried_again_without_starting_a_server` (`app/upgrade/tests.rs`). Left: a
  plain exiting server, where `Never` finds nobody for 20 s and the window then shows the banner.
- None of the other four is fixed:
  - #127: `grep -n 'fn flush' crates/jetty-ui/src/conn` prints nothing;
  - #129: `attach_new_here` sends with no guard (`app/empty_window.rs:147-163`);
  - #85: `ServerMsg::WindowClosed` is a unit variant (`messages/server.rs:57`);
  - #415: `POLL` is at `conn/threads.rs:19`.

**Binding:** `docs/engineering/standards.md` §1.3, §1.4, §2, §3; ADR-0012, ADR-0014, ADR-0029, ADR-0035, ADR-0037.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #85: how the window learns that the server is ending | `WindowClosed` (unit), sent for every close | A new appended `ServerMsg::Exiting`. The router sends it once to every window and empty window at its exit decision (`stop_listening`), which precedes every close of that exit (`exit.rs` module doc). The reader keeps it as a flag on the connection, not as a message to the window. It covers Quit All, `SIGTERM` (a reboot, a logout, a restart) and a panic exit. A window that closes itself in that instant sees it too, once the reader has read it. | `WindowClosed { reason }`: about 40 files change, every server, tray and e2e test pattern included. It also misses a window that the user closes while the server exits. |
| #85: which exits skip the launch flush | Only a window that ran Quit All itself | Any exit the server announced. On a reboot or logout, a flushed launch would start a server while the session ends. A gone server's ids mean nothing to the next server either (the rule `flush_on_exit` already keeps). | Quit All only: a `SIGTERM` stop still starts stray clients. |
| #85: protocol version | 30, then wire-boundary's bump | One more than the value wire-boundary leaves, with one history line. No compatibility path (v1 is a private rc). | – |
| #339 (triage D2): when a cut window may start a server | Never (`take_end` retries with `Never`) | `ServerStart::IfSocketGone`. Retry like `Never` while the socket file exists: an upgrade's step 3 keeps it (`Listening::release`), and a crash leaves it stale. Start a server as soon as a connect finds no socket file, because a clean exit removes it (`ipc.rs` `bind` doc, `run.rs:42`). A server started then waits for the finishing one's lock (`state_lock.rs` `take_lock`). When the upgrade holds starts (`reconnect_start` is `Never`), the retry stays `Never`. | Wait the full `AWAIT_SERVER` (20 s) before any start: 20 s of "connecting" for nothing. Start whenever nobody answers: reopens #519's step-3 race. |
| #127: what "flushed" means, and the bound | Nothing waits | `Connection::flush(bound)` puts a marker on the writer's own queue, and the writer acknowledges it once everything before it is written to the socket. A UDS write sits in the peer's receive queue, so the server reads it after this process exits. `exit_within` waits at most `WRITE_EXIT_WAIT` = 500 ms, before the launch flush. | A `Sync` round trip: it waits for the server to handle the messages, not only to receive them, and an exiting server answers no `Sync`. A counter of messages written needs shared state and a condvar. |
| #129: how long the guard holds | No guard | From the `SwitchWorkspace` until the `Synced` for a `Sync` sent right behind it. `Synced` follows every reply the attach caused, its view or its refusal notice (`ClientMsg::Sync` doc). A reconnect resets it. A press while it holds does nothing. | Until the view only: a refusal sends a notice, or nothing (`observers.rs` `attach_empty_window`), so the window would refuse every later choice. A timer: a slow server lets a second press through. |
| #415 | 100 ms poll | The issue's design, as written. | – |
| Where the new tests go | `conn/tests.rs` 1355 lines; `app/windows/tests.rs` 799; `router/exit.rs` 598 with its tests inline | Task 1 splits each file this plan adds to, before anything else (pure moves). | Growing files the standards' size rule already flags. |

## Global Constraints

- Execution worktree: `scripts/new-worktree.sh window-connection`. Then work in `~/Solutions/jetty-window-connection`
  (branch `plan/window-connection`), by `cd` or absolute paths. Never use the EnterWorktree tool: it stops for a
  permission prompt. Never commit on `main`.
- **Runs after wire-boundary.** Task 0 checks that it has landed and stops if it has not.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0").
  - A full gate takes up to an hour on this shared machine. Between commits inside a task, run the touched crates'
    `cargo test -p <crate>`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo fmt --check` and
    `RUSTDOCFLAGS="-D warnings" cargo doc -p <crate> --no-deps`.
  - The full gate runs at each task's end, and again in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-ui`, `jetty-protocol`, `jetty-server`, `plans`), staged by path, each
  carrying `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests: waits are channel receives with a timeout,
  `LIVENESS` (10 s) as their upper bound. Nothing blocks the UI thread except `exit_within`'s bounded waits, which run
  after the last frame.
- Shared files, kept to small edits:
  - `crates/jetty-ui/src/app.rs`: `on_exit` and `exit_within` only;
  - `app/session.rs`: the `Synced` arm only;
  - `app/test_support.rs`: append only;
  - `crates/jetty-server/src/router.rs`: one field.
- **Untouched.** At every task this prints nothing: `git diff main...HEAD -- apps crates/jetty-platform crates/jetty-core
  crates/jetty-config crates/jetty-vt crates/jetty-term crates/jetty-context crates/jetty-agents crates/jetty-render
  crates/jetty-dbus crates/jetty-protocol/src/keeper.rs crates/jetty-server/src/router/takeover
  crates/jetty-server/src/router/launch.rs crates/jetty-server/src/router/reattach.rs crates/jetty-ui/src/app/link_worker
  crates/jetty-ui/src/app/link_worker.rs crates/jetty-ui/src/app/activity crates/jetty-ui/src/app/pointer.rs
  crates/jetty-ui/src/pointer crates/jetty-ui/src/app/settings_dialog crates/jetty-ui/src/settings_state
  crates/jetty-ui/src/settings_state.rs tools/jetty-latency-probe docs/adr`.
- Keep a ledger of rulings: each deviation, its reason, and its cost if wrong. Write it into this file at the end as
  "## Ledger of rulings".

## Review Focus

1. **A reader that `close` cannot wake.** `SocketClose` ignores a failed `shutdown`. With no timeout left, a reader
   on such a socket blocks until the process exits. Each reconnect drops a `Connection` (`spawn_restart`,
   `connect_again`), so a blocked reader would leak one thread per reconnect. Task 2's socket test pins the wake on
   Linux. Task 2 also checks that `shutdown` on a connected UDS cannot fail while the fd is open.
2. **A stale socket file from a crash, then a pre-`Welcome` cut.** `IfSocketGone` waits 20 s, then shows the banner,
   as `Never` does today; Reconnect then starts a server (`listen_at` replaces the stale file). The keeper usually
   restarts a crashed server first. Pinned by `a_cut_retry_waits_while_a_stale_socket_file_remains`.
3. **`Exiting` racing the user's own close.** A window closed by its user while the server exits skips the flush only
   if the reader read `Exiting` before `on_exit`. A window whose server announced nothing (a natural exit after its
   last terminal) still flushes, which is right: that launch is a window the user asked for.
4. **A `Sync` that could not be sent.** If `SwitchWorkspace` is queued but its `Sync` is refused, no guard is set:
   today's behaviour, and only possible when the connection ends between the two calls. Pinned by
   `a_press_whose_sync_is_not_sent_sets_no_guard`.
5. **A plain server exiting mid-handshake, end to end** (a real server, a real window) is NOT MEASURED. Task 4 pins
   the connect over real sockets, and `take_end` over the pair.

---

## Task 0: Pre-flight

- [ ] wire-boundary has landed: both `git log main --oneline | grep -i -E 'wire.?boundary'` and
      `git log --diff-filter=D --oneline main -- docs/superpowers/plans/2026-12-14-wire-boundary.md` print a line.
      If either prints nothing, stop and ask the owner.
- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts, and
      `cargo test -p jetty-ui --lib conn::` and `cargo test -p jetty-e2e --test connection`.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-ui/src/conn crates/jetty-ui/src/app/connection.rs
      crates/jetty-ui/src/app/empty_window.rs crates/jetty-ui/src/app/session.rs crates/jetty-ui/src/app/windows
      crates/jetty-ui/src/app.rs crates/jetty-protocol crates/jetty-server/src/client.rs
      crates/jetty-server/src/router/exit.rs crates/jetty-server/src/router/connections
      crates/jetty-tray/src/service/messages.rs tools/jetty-drainbench tests/e2e/tests/connection.rs`. Read each
      diff and adjust the tasks with a ruling. After wire-boundary, re-verify:
      - `grep -n 'pub const PROTO_VERSION' -B4 crates/jetty-protocol/src/lib.rs`: the value and the last history line;
      - the last `ServerMsg` variant and its index: `grep -n '("JettyMode"' -A4 crates/jetty-protocol/tests/samples/mod.rs`;
      - the exhaustive `ServerMsg` matches: `git grep -n 'ServerMsg::HandedOff' -- crates apps tools tests`;
      - whether `Sync`'s budget weight changed (`grep -n 'Sync' crates/jetty-server/src/client.rs`): #129 sends one
        `Sync` per attach;
      - whether wire-boundary's window items edited `app/connection.rs` or `conn/`.
- [ ] Re-locate what the tasks name, and record the lines:
      - `grep -n 'POLL\|recv_timeout\|set_read_timeout' crates/jetty-ui/src/conn/*.rs`;
      - `grep -n 'fn take_end\|cut_retried\|ServerStart::' crates/jetty-ui/src/app/connection.rs`;
      - `grep -n 'fn attach_here\|fn attach_new_here\|fn close_empty_window' crates/jetty-ui/src/app/empty_window.rs`;
      - `grep -n 'fn flush_on_exit\|fn flush_launches\|fn exit_within\|fn on_exit' -r crates/jetty-ui/src/app.rs crates/jetty-ui/src/app/windows*`;
      - `grep -n 'fn stop_listening\|fn tell_windows' -r crates/jetty-server/src/router`.
- [ ] List the jetty-ui tests that assert an exact sent list holding a `SwitchWorkspace`:
      `grep -rn 'SwitchWorkspace' crates/jetty-ui/src --include='*.rs' | grep -v '^.*src/app/empty_window.rs'`. Today
      these include `app/dialogs/tests.rs` (the New Workspace test) and the outcome table in `app/keys.rs`. Task 5
      adds a `Sync` behind each such message.

## Task 1: Test files split before they grow (pure moves)

- **Files:**
  - `crates/jetty-ui/src/conn/tests.rs` (1355 lines). Keep the fake (`Fake`, `Server`, `Gate`, `Woken`) and the
    helpers in `tests.rs`. Move the socket connect tests (`accept_handshake` to the end) to `conn/tests/socket.rs`,
    the process-stop tests (`ChildGuard` to `stop_sends_term_then_kill`) to `conn/tests/stop.rs`, and the end and
    order tests (`window_closed_is_not_server_gone` to `dropping_the_connection_stops_the_threads`) to
    `conn/tests/ends.rs`. Add `mod socket; mod stop; mod ends;` to `tests.rs`; children keep private access.
  - `crates/jetty-ui/src/conn/mod.rs` (399 lines): move `UiError` and its `From` to `conn/error.rs`, re-exported
    as before.
  - `app/connection.rs`: its inline tests go to `app/connection/tests.rs`. The "A connection cut before `Welcome`"
    block of `app/upgrade/tests.rs` (`cut_connects` and its two tests) moves there too. `connects_to` moves to
    `app/test_support.rs` (appended) for both files.
  - `app/empty_window.rs`: its inline tests go to `app/empty_window/tests.rs`.
  - `app/windows/tests.rs` (799 lines): the exit tests move to `app/windows/tests/exit.rs`, declared with
    `mod exit;` in `tests.rs`. They are `pending_launches_flush_on_exit`,
    `the_exit_flush_opens_every_launch_on_the_exiting_thread`, `a_quitting_window_does_not_wait_for_its_launches`,
    the `Detach` test near line 715 and `quitting_or_a_gone_server_skips_the_flush`.
  - `crates/jetty-server/src/router/exit.rs`: its inline tests go to `router/exit/tests.rs`.
- **Requirement:** test names and assertions unchanged; only `mod`/`use` lines and visibility change. Equal test
  counts before and after for `cargo test -p jetty-ui --lib` and `cargo test -p jetty-server --lib router::exit`.
- [ ] Move, count, run the untouched check and `scripts/check.sh`. Two commits:
      `refactor(jetty-ui): the connection, empty window and exit tests load from their own files` and
      `refactor(jetty-server): the router exit tests load from their own file` (`Refs #415 #85`).

## Task 2: The reader blocks; closing the transport wakes it (jetty-ui, #415)

- **Files:** `conn/transport.rs`, `conn/threads.rs`, `conn/mod.rs` (module doc), `conn/tests.rs`, `conn/tests/*.rs`.
- **Interfaces:**
  - `RecvHalf::recv(&mut self) -> io::Result<ServerMsg>`: blocks; end of stream, including after `Close::close`, is
    `Err(UnexpectedEof)`. `recv_timeout` and `POLL` go.
  - `SocketRx::recv` sets no read timeout; `FrameReader`'s `Ok(None)` is `UnexpectedEof`. Drop the
    `set_read_timeout` import.
  - `handshake`'s `recv` closure checks `stop` once before it blocks (`Interrupted` if set). It maps `UnexpectedEof`
    to `Ok(None)` for `client_handshake`.
  - `read_until_end` loops on `recv`. After each message, `stop` set → return. An error with `stop` set → return
    without `end`. Otherwise `end(ServerGone)`.
- **Tests:**
  - Convert the fake. `FakeRx::recv` blocks on `steps.recv()`; a disconnected channel is `eof()`. `Step` becomes
    `io::Result<ServerMsg>`. Every assertion is kept. `FakeRx` counts its `recv` calls in an `Arc<AtomicUsize>` that
    the test's `Server` end reads (`recvs()`). Do not log them as `Seen` entries:
    `messages_queued_before_welcome_follow_attach_in_order` asserts the exact log.
  - `close_wakes_a_blocked_reader` (`tests.rs`): `scripted(vec![Ok(welcome())])`, `open`, `wait_for` Ready, drop the
    connection. `until_released()` returns within `LIVENESS`. Then `recvs()` is exactly 2: the one that took
    `Welcome`, and the blocked one that `close` woke. Break: `Drop for Connection` skips `close.close()`;
    `until_released` times out.
  - `the_socket_reader_wakes_when_the_connection_is_dropped` (`tests/socket.rs`). Reuse
    `a_frame_over_the_handshake_cap_arrives_once_welcomed`'s server shape: the server does `accept_handshake`,
    then reads until the client hangs up. The client connects with `connect_or_start_at(.., &mut no_wait, ..)`, waits
    for Ready, sends nothing, and is dropped. The server's read returns `None` within `LIVENESS` (a channel from its
    thread). Break: `SocketClose::close` does nothing.
  - Keep `dropping_the_connection_stops_the_threads`. It is the handshake-wait case: no `Welcome`, then drop.
- [ ] Settle Review Focus 1: read `shutdown(2)`'s errors for a connected `AF_UNIX` stream, and record the answer.
- [ ] Convert, red, implement, breaks, `scripts/check.sh` and `grep -n 'POLL\|recv_timeout' crates/jetty-ui/src/conn`
      (nothing). Commit `perf(jetty-ui): the connection's reader blocks until a message or the close` (`Refs #415`).

## Task 3: An exiting window flushes what it queued (jetty-ui, #127)

- **Files:** `conn/mod.rs`, `conn/threads.rs` (`write_loop`), `conn/peer.rs`, `conn/tests/ends.rs`,
  `conn/tests.rs`, `app.rs` (`on_exit`, `exit_within`), `app/connection.rs`, `app/connection/tests.rs`,
  `app/windows/tests/exit.rs`, `app/upgrade/tests.rs` (the one `exit_within` call).
- **Interfaces:**
  - The writer's queue carries `pub(super) enum Out { Msg(ClientMsg), Flush(Sender<()>) }`. `Connection::send` is
    unchanged for callers. `Peer::sent` returns the messages only.
  - `pub(crate) fn Connection::flush(&self, bound: Duration) -> bool`: `true` once every message queued before the
    call is written. `false` when `bound` passes, or at once when the writer is gone (the marker's `Sender` drops
    with the queue). A `pair()` connection has no writer, and its `flush` is `true` at once.
  - `write_loop` acknowledges a `Flush` when it reaches it, and only once it holds the sending half.
  - `pub(super) const WRITE_EXIT_WAIT: Duration = Duration::from_millis(500)` in `app/connection.rs`.
  - `fn exit_within(&mut self, write_wait: Duration, launch_wait: Duration)`, in order: close the dialog, `Detach`,
    `flush(write_wait)` when there is a connection (logged at `debug` when `false`), then `flush_launches`.
    `on_exit` passes `(WRITE_EXIT_WAIT, LAUNCH_EXIT_WAIT)`.
  - `#[cfg(test)] pub(crate) fn Connection::stuck_writer_for_test() -> (Connection, impl FnOnce())`, in
    `conn/tests.rs`: a Ready connection over `Fake` whose sends after the handshake wait at a `Gate`, and the closure
    that opens it.
- **Tests:**
  - `conn/tests/ends.rs`:
    - `flush_returns_once_what_was_queued_is_written`. A fake with a send gate after the handshake's sends. Ready,
      then `send(Detach)`. On a thread, call `flush(LIVENESS)`. `server.wait` for `SendWaiting`: the flush has not
      returned (its channel is empty). Open the gate. The flush returns `true`, and `Sent(Detach)` precedes it.
    - Adversarial:
      - before `Welcome`, a flush waits; then `Welcome` arrives, and the flush returns `true` after `Attach` and the
        queued message;
      - a connection whose handshake failed (`eof()` first) → `flush(LIVENESS)` is `false` within 5 s;
      - a gate that never opens → `flush(100 ms)` is `false`;
      - two flushes in a row both return `true`.
    - Break: the writer acknowledges a `Flush` as it dequeues it, before the writes ahead of it.
  - `app/connection/tests.rs`: `an_exit_waits_up_to_its_bound_for_the_last_messages`. Use
    `ClientApp::for_test()` with `server = Server::Live(stuck_writer_for_test().0)`, then
    `exit_within(200 ms, Duration::ZERO)`. Its elapsed time is ≥ 200 ms and < `LIVENESS`; open the gate afterwards.
    Adversarial: over the pair (`for_test()` as is), `exit_within(LIVENESS, ZERO)` returns within 5 s. Break: remove
    the flush call.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit
      `fix(jetty-ui): a closing window flushes its last messages before it exits` (`Refs #127`).

## Task 4: A window cut before `Welcome` starts a server once the socket is gone (jetty-ui, #339)

- **Files:** `conn/connect.rs`, `conn/tests/socket.rs`, `app/connection.rs` (`take_end`), `app/connection/tests.rs`.
- **Interfaces:**
  - `ServerStart::IfSocketGone`, with its rustdoc stating the rule in the decision table.
  - `fn socket_gone(e: &PlatformError) -> bool`: `PlatformError::Io { source, .. }` with `source.kind() == NotFound`.
  - `fn await_or_start(path: &Path, start: impl FnOnce() -> io::Result<()>, wait: Duration, sleep: &mut dyn
    FnMut(Duration)) -> Result<Stream, UiError>`. It tries with `retry_connect`'s backoff for up to `AWAIT_SERVER`.
    On the first failure that `socket_gone` names, it runs `start` and then `retry_connect(path, wait, sleep)`.
    An `UntrustedPeer` is returned at once. `connect_or_start_at` routes `IfSocketGone` here, starting with its first
    failure.
  - `take_end` retries with `IfSocketGone`, or with `Never` when `self.upgrade.reconnect_start(Instant::now())` is
    `Never`. Its doc comment says so.
- **Tests (`tests/socket.rs`):**
  - `a_cut_retry_starts_a_server_once_the_socket_file_is_gone`: no file at `path`. `start` counts and runs
    `serve_once(&path)`. Expect one start, and the connection attaches what it asked.
  - `a_cut_retry_waits_while_a_stale_socket_file_remains`: make a stale file with
    `drop(std::os::unix::net::UnixListener::bind(&path))` and assert `path.exists()`. `start` panics while the file
    exists. The sleep closure counts waits, and removes the file at the 3rd. Expect one start after the removal and
    ≥ 3 waits. Second case: at the 3rd wait, `serve_once(&path)` binds instead (`listen_at` replaces the stale file).
    Expect a connection, and no start.
  - `a_cut_retry_gives_up_while_the_stale_file_stays`: the waits sum to `AWAIT_SERVER` (within one backoff),
    `Err(UiError::Connect(_))`, and no start.
  - Break: route `IfSocketGone` to the `Never` arm; the first test fails.
- **Tests (`app/connection/tests.rs`):**
  - Rename `a_connection_that_ends_before_welcome_is_tried_again_without_starting_a_server` to
    `..._is_tried_again_starting_a_server_only_once_the_socket_is_gone`. Its expected second request becomes
    `(AttachTo::Default, IfSocketGone)`. The second cut still shows the banner.
  - `a_cut_while_the_upgrade_holds_starts_is_retried_with_never`: `app.upgrade.hold_server_start(Instant::now())`,
    then as above. Expect `[(Default, Never), (Default, Never)]`.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit
      `fix(jetty-ui): a window cut before Welcome starts a server once the old socket is gone` (`Refs #339`).

## Task 5: An empty window attaches one workspace per choice (jetty-ui, #129)

- **Files:** `app/empty_window.rs`, `app/empty_window/tests.rs`, `app/session.rs` (`Synced` arm),
  `app/windows.rs` (rename only), and the tests Task 0 listed.
- **Interfaces:**
  - `EmptyWindow` gains `attaching: Option<u64>`.
  - `fn attaching(&self) -> bool`.
  - `fn attach_sent(&mut self, sync: u64)`.
  - `fn synced(&mut self, id: u64)`: clears `attaching` when its id ≤ `id`.
  - `attach_here` and `attach_new_here` do nothing while `attaching()`. Otherwise they send the `SwitchWorkspace`,
    then `ClientMsg::Sync { id }` with `id = self.windows.next_sync()`. Only when both were queued (`try_send`) do
    they call `attach_sent(id)`. `attach_new_here` closes the overlay only when it sent.
  - Rename `WindowsUi::next_tab_sync` to `next_sync`. Its doc: one rising id for every `Sync` the window sends.
  - `ServerMsg::Synced { id }` → `self.windows.tab_synced(id); self.empty.synced(id);`. `reset` already rebuilds
    `EmptyWindow`, which ends the guard on a reconnect.
- **Tests (`empty_window/tests.rs`).** The state: `ClientApp::for_test()`, `settle()`,
  `app.empty = EmptyWindow::new(&AttachTo::Overview)`, as `dialogs/tests.rs`'s New Workspace test builds it.
  - `a_second_new_window_before_the_view_sends_nothing`: `run(Command::NewWindow)` twice → `take_sent()` is exactly
    `[SwitchWorkspace { NewWorkspace, .. }, Sync { id }]`.
  - Adversarial:
    - NewWindow, then NewTab, then `start_new_workspace(None)`, then an Overview `AttachHere(Workspace(4))` → one
      `SwitchWorkspace` in all;
    - a refusal: `deliver(Notice)`, then `deliver(Synced { id })` → the next AttachHere sends again;
    - `Synced { id - 1 }` keeps the guard;
    - the view arrives (`deliver(Workspace(..))`) → `has_workspace()`, and NewWindow now goes through `queue_launch`
      (no `SwitchWorkspace`);
    - a reconnect (`app.reconnect()`, test_support) while the guard holds → `!app.empty.attaching()`.
  - `a_press_whose_sync_is_not_sent_sets_no_guard`: under the upgrade overlay (`deliver(ServerMsg::Upgrading)`)
    nothing is sent and `attaching()` stays false.
  - Break: `attach_new_here` skips the guard check.
  - Update each test from Task 0's list to expect the trailing `Sync`.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-ui): an empty window attaches one workspace per choice` (`Refs #129`).

## Task 6: The server says it exits; the window then opens no launch (protocol, server, window; #85)

One compile unit. A new variant breaks every exhaustive `ServerMsg` match, so commit A carries all of them.

- **Files:**
  - Commit A: `jetty-protocol` `messages/server.rs`, `caps/server.rs`, `lib.rs` (`PROTO_VERSION` and its history
    line), `tests/golden.rs`, `tests/samples/mod.rs`; `jetty-server/src/client.rs` (both matches);
    `jetty-tray/src/service/messages.rs`; `tools/jetty-drainbench/src/client.rs`; `jetty-ui/src/conn/{mod,threads,
    shared}.rs`, `conn/tests/ends.rs`. `cargo clippy --workspace --all-targets -- -D warnings` names any match this
    list missed.
  - Commit B: `jetty-server/src/router/exit.rs`, `router.rs` (field `exit_announced: bool`),
    `router/exit/tests.rs`, `tests/e2e/tests/connection.rs`.
  - Commit C: `jetty-ui/src/app/windows.rs`, `app/windows/launch.rs`, `app/windows/tests/exit.rs`.
- **Interfaces:**
  - `ServerMsg::Exiting`, appended after the last variant. Its rustdoc: sent once to every window and empty window
    at the exit decision, before any is closed. Never to the tray helper. A window closed after it opens none of its
    queued windows. "Added in `PROTO_VERSION` N." It weighs the overhead alone in `client.rs`, and is queued in
    order. The tray and drainbench ignore it.
  - jetty-ui: `Shared.exiting: AtomicBool`. `handle` keeps `Exiting` as the flag and hands the window nothing.
    `pub fn Connection::server_exiting(&self) -> bool`.
  - jetty-server: `fn announce_exit(&mut self)` in `exit.rs`. It runs once (`exit_announced`), called first in
    `stop_listening`, and does `self.connections.tell_windows(&ServerMsg::Exiting)`.
  - jetty-ui: `flush_launches` skips when `self.life.quitting() || self.server_exiting()`.
    `ClientApp::server_exiting` reads `self.server.conn().is_some_and(Connection::server_exiting)`.
    `flush_on_exit(ending: bool, conn)` keeps its shape: rename the parameter, and update its doc.
- **Tests:**
  - Protocol:
    - golden bytes for `Exiting` at its index (Task 0's);
    - its sample and its row in the variant table;
    - `validate_server_msg` accepts it.
  - `conn/tests/ends.rs`: `exiting_is_kept_and_not_handed_to_the_window`. Script `[Welcome, Exiting, WindowClosed]`.
    `until_end` yields no `Msg(Exiting)` and ends `End(Closed)`, and `server_exiting()` is true. Adversarial:
    `Exiting` alone leaves the state Ready with the flag set; a connection with no `Exiting` reads false.
  - `router/exit/tests.rs`: `the_exit_decision_tells_every_window_before_it_closes_any`. State: `RouterHarness`
    with window 1 (`Default`), window 2 (`Overview`) and a tray link (`AttachTo::Tray`); `from(1, QuitAll, ..)`.
    Expect:
    - `sent(1)` and `sent(2)` each hold exactly one `Exiting`, before `WindowClosed`;
    - `sent(3)` holds no `Exiting`.

    Adversarial:
    - a second `stop_listening()` sends nothing more;
    - the `SIGTERM` path (`end_for_restart`) announces too;
    - an ordinary close sends `WindowClosed` with no `Exiting`. Window 1's last terminal closes while window 2 still
      shows a workspace with a terminal.

    Break: `announce_exit` after the close loop, or not called.
  - e2e:
    - `the_server_says_it_exits_before_it_closes_the_window`: `drop(server)`, `wait_end` → `Closed` and
      `conn.server_exiting()`;
    - `an_ordinary_close_does_not_say_the_server_exits`: a second window keeps the server, the first closes its
      only terminal → `Closed` and `!server_exiting()`.
  - `app/windows/tests/exit.rs`: `a_launch_queued_before_another_windows_quit_all_is_not_opened`. Use the state of
    `a_quitting_window_does_not_wait_for_its_launches`: `recording_open`, `held_app`, `send_launch(ws(3))`. Then
    `deliver(Exiting)`, `deliver(WindowClosed)`, drain, and `flush_launches(30 s)`. It returns within 5 s and opens
    nothing. Adversarial: the same with no `Exiting` opens `ws(3)`. Break: `flush_launches` ignores
    `server_exiting`. Update `quitting_or_a_gone_server_skips_the_flush` for the renamed parameter.
- [ ] Red, implement, breaks. Run `scripts/check.sh` at each commit:
      - A: `feat(jetty-protocol): the server can say it is exiting` (`Refs #85`);
      - B: `feat(jetty-server): the exit decision tells every window before it closes any` (`Refs #85`);
      - C: `fix(jetty-ui): a window the exiting server closed opens no queued launch` (`Refs #85`).

## Task 7: Close the plan

- [ ] **Follow-ups.** Do the closely related ones that need no owner ruling and take about half a day or less, and
      land them with this work. Candidates:
      - #45's banner prefix in `app/connection.rs` `failure_text`, if it still repeats ("Could not reach the Jetty
        server: could not connect to the Jetty server: …"). Comment on #45 with what landed.
      - Anything this plan's reviews find in `conn/` or `app/connection.rs`.

      File an issue for each deferred item, with a recommendation: anything that needs an owner ruling, a hand
      check, another wave-2 plan's files, or a new design.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then run `git log --oneline <old-base>..main` over the
      paths Task 0 listed, and re-read each change against this plan (settings-dialog, links-window and drag-select
      edit jetty-ui). Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, with every count, and the untouched check.
- [ ] Write "## Ledger of rulings" here: the base sha, Task 0's counts and answers, Task 2's `shutdown` answer, and
      each ruling. Commit `docs(plans): the window connection plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] **Issues**, each comment naming the sha:
      - `gh issue close N --comment "Landed in <sha>: <one line>"` for #127, #129, #85 and #339;
      - #415: close it too. The comment says the idle-CPU number (`bench-idle-mem.sh`'s per-thread INFO lines) is
        owner-run and not measured here.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section:
      - what shipped goes into the `conn` module doc (threads, flush, `Exiting`), the `ServerStart` docs, `exit.rs`'s
        module doc and the protocol rustdoc;
      - Review Focus 2 and 5 go into issues if still open;
      - `git grep -n 2026-12-14-window-connection` and de-link each hit;
      - delete the file, commit naming the sha that holds its last version, and land it with `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/window-connection` branch. Report the ledger, the counts, the
      issues filed, and Review Focus 5 as NOT MEASURED.

## Ledger of rulings

Base: `main` at eccbbb18; rebased once onto c773aa6c (clean). Executed subagent-driven; each task had a spec and
quality review, then a whole-branch review and one fix wave.

**Task 0.** wire-boundary landed (8f550e57, retired fd347ee2). `PROTO_VERSION` was 30, so this plan takes 31; the
last `ServerMsg` was `JettyMode` at 31, so `Exiting` is 32. client.rs keeps one exhaustive `ServerMsg` match (the
queue budget weighs by encoded size). The base gate ran over Task 1's in-progress moves and is void (R6); Task 1's
gate is the first full count: Passed 6480, Failed 0.

**Task 2's `shutdown` answer (Review Focus 1).** On Linux, `shutdown(2)` on a connected `AF_UNIX` stream returned 0
in every case probed (peer closed, never connected); a reader whose peer closed sees end of stream at once. Closing
always wakes the reader, so a reconnect leaks no thread. The socket test observes the reader thread's return.

**Gates.** After the rebase: scripts Passed 299, Failed 0; cargo Passed 6611, Failed 0, Ignored 40; deny ok. After
the fix wave (ea2145cf): cargo Passed 6613, Failed 0, Ignored 40; every script test Failed 0. The untouched check
printed nothing at every task.

**Rulings** (each: what, why, cost if wrong).
- R1: `app/session.rs`'s ignore arm also lists `Exiting`, beyond "the `Synced` arm only": the match is exhaustive.
  Cost: none.
- R2: every `exit_within` caller takes the two-argument form, the moved Detach test too. Cost: none.
- R3: no `app/keys.rs` outcome table exists; only the New Workspace test's empty-window case gained the trailing
  `Sync`. Cost: none.
- R6: the base gate is void (it ran over Task 1's edits); `main` eccbbb18's last code commit landed through the gate.
  Cost: a pre-existing failure would have shown at Task 1's gate.
- R7: the read loop checks `stop` as soon as `recv` returns, before handling, so nothing is delivered after a drop.
  Cost: none (stricter than the plan).
- R9: `close_wakes_a_blocked_reader` is bounded by `LIVENESS`, not #415's 1 s: `recvs() == 2` proves the close woke
  it, and a 1 s wall clock flakes on a loaded machine. Cost: a slow wake (under 10 s) would pass.
- R10: the socket wake test builds its connection with `Connection::new` over the real socket transport, not
  `connect_or_start_at`, which has no hook to see the reader return. Cost: none; other socket tests cover connecting.
- T3-R3: one before-`Welcome` flush test queues the marker itself behind `Detach`, the only deterministic catch of a
  writer that acknowledges early. Cost: the test reads a private field.
- T3-R4: `Connection` keeps `writer: bool`, so a pair's flush is `true` at once. Cost: one bool.
- T3-R5 / R16: `exit_within` flushes whenever there is a connection, an ended one too (`false` at once, logged at
  debug in words true on every path). Cost: one at-once `false`.
- T5-R1: the Overview's AttachHere is tested through `attach_here`, as `push_effect` is private to the overview.
  Cost: the overview-to-`attach_here` wiring has no new test.
- R11: single window mode's `queue_launch` sends `SwitchWorkspace` unguarded; from an empty window only the server
  reaches it (`queue_window`, a summons), never a user's press. Cost: a server summons during a pending attach could
  attach a second workspace.
- R12: Task 6's commits A and B ran workspace build, clippy and the touched crates' tests; the full gate ran after C.
  Cost: none for a compile break.
- R13: `Router` carries `#[expect(clippy::struct_excessive_bools)]` for `exit_announced`, which cannot reuse `ending`
  (Quit All only). Cost: one lint expectation until an exit-phase type replaces the flags.
- R14: a window welcomed before the stop whose `Attach` arrives after it, and a window held for relaunched windows,
  are closed without `Exiting`. Neither has shown a workspace, so neither holds a user's queued launch (NOT
  MEASURED); the exit module doc and the protocol rustdoc say so. Cost: a stray launch in a narrow race.
- R17: `conn/mod.rs` (426 lines) stays whole: it is the `Connection` type and its API. Cost: 26 lines past the guide.
- R18: on the panic exit an empty window is told `Exiting` and closed later by `close_observers`; the router test
  stops before that and asserts only that `Exiting` comes first. Cost: none.

**Follow-ups done here.** #45's repeated banner prefix (`failure_text`); #645 (the upgrade tests split by subject);
the flush tests in their own file; the panic exit's `Exiting` test; doc corrections from the final review.

**Left open.** Review Focus 5 (a real exiting server mid-handshake, end to end) is NOT MEASURED: filed as an issue.
The Windows port (#21) must revisit `IfSocketGone`, which relies on a clean exit removing the socket file: commented
there. The idle-CPU number for #415 is owner-run.
