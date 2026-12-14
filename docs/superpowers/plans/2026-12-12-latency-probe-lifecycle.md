# Latency Probe Target Lifecycle Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Three of #9's lifecycle items. The spike readiness check waits for a *listening* socket, not just a bound
one. A test pins that `Children` kills the last-started child first. Another pins that a group kill also takes a
child's grandchildren.

**Architecture:** All in `tools/jetty-latency-probe/src/target/process.rs` (plus one call site in `spike.rs`).
- `socket_listed` becomes `abstract_socket_listening`. It and `path_socket_listening` share one private
  `listening(table, at)` that reads the flags, state and path columns once. The column layout is then described
  once.
- `Children::kill_all` becomes `self.kill_each(kill_and_reap)`. `kill_each` owns the order (last started first);
  `kill_and_reap` is today's loop body, unchanged. The order test passes its own closure to `kill_each`.
- The grandchild test watches the grandchild through a pidfd (`rustix::process::pidfd_open`) and waits on it with
  `rustix::event::poll` and a timeout: a blocking wait, not a sleep loop.
- `process.rs`'s tests then outweigh its code, so they move to `target/process/tests.rs` first.

**Tech Stack:** Rust 1.100, edition 2024; `rustix` 1.1 (features `process` and `event` are already on in the
workspace: `pidfd_open`, `poll`). No new dependency, no new feature. Linux 5.3 or later (pidfd), which the crate's
targets already need.

**Spec:** issue #9 ("latency-probe: target lifecycle edge cases and test gaps"):
- the readiness bullet: "The spike readiness check matches the socket path in /proc/net/unix without the listening
  flag (fails safe as TargetExited)";
- the test-gap bullet: "process-group kill of grandchildren";
- `Children`'s documented order "last started first (a client before its server)" (`process.rs:84`), which no test
  pins (ledger of the retired `2026-12-12-latency-probe-split.md`, ruling 8; read it with
  `git show 758c95dc:docs/superpowers/plans/2026-12-12-latency-probe-split.md`).

**Binding:** `docs/engineering/standards.md` §2, §3.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How the kill order is tested | `kill_all` drains `list` in reverse and kills each child inline. No test can see the order: both children are dead by the time it returns, and any witness process races the second kill. | A seam: `fn kill_each(&mut self, kill: impl FnMut(&str, Child))` drains in reverse and calls `kill`; `kill_all` passes `kill_and_reap`. The test passes a closure that records the name, then calls `kill_and_reap`. | No order test, which leaves #9's stated order unpinned. Or a witness process, which is racy. |
| How the grandchild's death is observed | Untested. | A pidfd on the grandchild, polled with a 5 s timeout. The poll returns as soon as the grandchild exits, so it is a blocking wait, not a sleep. The grandchild's pid comes from the child's stdout, by a blocking `read_line`. | `PR_SET_CHILD_SUBREAPER` on the test process: it changes reparenting for every test in the binary. Polling `/proc/<pid>`: the standards forbid it. |
| What the readiness check requires | `socket_listed` matches `@name` in the path column alone. | The same rule as `path_socket_listening`: flags `00010000` (`__SO_ACCEPTCON`) and state `01`. A bound socket that is not listening makes the probe keep waiting, up to `READY_TIMEOUT`, instead of starting the client too early. | Keep today's behaviour: a client started against a bound socket exits, and the probe reports `TargetExited` with a misleading cause. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh probe-lifecycle` (`~/Solutions/jetty-probe-lifecycle`, branch
  `plan/probe-lifecycle`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit. Report counts ("Passed: N, Failed: 0").
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits, scope `jetty-latency-probe`. Stage by path. Every commit carries `Refs #9`.
- Behaviour changes only where Task 2 says so (the readiness check). Moved code keeps its body; moved tests keep
  their names and assertions.
- **Untouched:** `git diff main...HEAD -- tools/jetty-latency-probe/src/linux.rs tools/jetty-latency-probe/src/lib.rs
  tools/jetty-latency-probe/src/measure.rs tools/jetty-latency-probe/src/measure tools/jetty-latency-probe/tests scripts`
  prints nothing at every task.
- Standards:
  - no `unwrap`/`expect` outside tests;
  - no sleep as synchronisation in a test (the pidfd poll is a bounded blocking wait);
  - no change to the process environment in tests;
  - no intra-doc link from a public item to a private one.
- Another plan, `2026-12-12-latency-probe-measure-split.md`, may run at the same time. It touches only
  `src/measure.rs` and `src/measure/`; this plan touches neither.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings" and report it.
- The closing task (Task 4): rebase onto `main`, `scripts/check.sh` green with counts, land with `scripts/land.sh`,
  comment on #9 with the landed sha, and remove the worktree and branch.

## Review Focus

1. **The spike launch still starts.** The real spike server listens, so the stricter check passes as soon as it
   does. `a_spike_launch_starts_the_client_once_the_server_listens` binds a real `UnixListener` and pins this.
2. **A bound-but-not-listening server** waits up to `READY_TIMEOUT`, then fails with `NotListening`. It does not
   start the client. Task 2's predicate test pins the predicate; the wait loop itself is unchanged.
3. **The kill order:**
   - client before server;
   - each child's group first, then the child alone if the group is gone;
   - each child reaped.

   `kill_and_reap` is the moved body. Task 3's test pins the order, and the moved
   `running_drop_kills_and_reaps_children` pins the reaping.
4. **A grandchild that outlives its parent's death.** Task 3's grandchild test kills the parent's group while the
   grandchild is alive. A grandchild that left the group (`setsid`) is out of reach by design; the module doc says
   so (Task 3 adds the sentence).
5. **Real launches with a display** (a spike window) reach only the ignored live tests:
   `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture` is the owner's check, NOT MEASURED here.

## Out of scope

The rest of #9:
- ~~the pid reuse window~~ (taken at the owner's request: Task 3a, ruling 1);
- a spike window outliving its shell;
- SIGHUP;
- `TargetUnresponsive`'s partial block;
- the live tests' signal handler;
- ~~Alacritty's user config~~ (taken at the owner's request: Task 3b, ruling 1);
- a cancel in the middle of a block.

`measure.rs` is another plan's.

## File structure (after Task 3)

| File | Holds |
|---|---|
| `src/target/process.rs` | As today, plus `listening`, `abstract_socket_listening` (was `socket_listed`), `kill_each`, `kill_and_reap`; `#[cfg(test)] mod tests;` |
| `src/target/process/tests.rs` | `process.rs`'s tests, moved, plus Tasks 2 and 3's new tests |
| `src/target/spike.rs` | One call renamed: `abstract_socket_listening(table, &socket)` |

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts and
      `cargo test -p jetty-latency-probe --lib target::process` (7 passed at 260e250a) in the ledger.
- [ ] `git log --oneline 260e250a..main -- tools/jetty-latency-probe/src/target`. For each commit listed, read its diff and
      adjust the tasks with a ruling.
- [ ] Re-locate: `grep -n 'fn socket_listed\|fn path_socket_listening\|fn kill_all\|#\[cfg(test)\]' tools/jetty-latency-probe/src/target/process.rs`
      and `git grep -n socket_listed tools/jetty-latency-probe` (`process.rs`, `spike.rs:5` and `:85`). Record them.

## Task 1: `process.rs`'s tests move to `process/tests.rs`

- **Files:** Create `src/target/process/tests.rs`. Modify `src/target/process.rs`.
- **Requirement:** A pure move, `#[cfg(test)] mod tests;`. The 7 tests keep their names and assertions; only `use`
  lines change.
- [ ] Move. Run `cargo test -p jetty-latency-probe --lib target::process`: 7 passed. Untouched check,
      `scripts/check.sh`. Commit: `refactor(jetty-latency-probe): the process tests load from their own file`.

## Task 2: The spike readiness check waits for a listening socket

- **Files:** Modify `src/target/process.rs`, `src/target/process/tests.rs`, `src/target/spike.rs`.
- **Interfaces:**
  - `fn listening(table: &str, at: impl Fn(&str) -> bool) -> bool`. Private. True if some row after the header has
    flags (4th column) `00010000`, state (6th) `01`, and a path (8th) that `at` accepts.
  - `pub(super) fn abstract_socket_listening(table: &str, name: &str) -> bool` is
    `listening(table, |path| path.strip_prefix('@') == Some(name))`. It replaces `socket_listed`.
  - `path_socket_listening` becomes `listening(table, |p| Path::new(p) == path)`, with the same doc.
- **Tests (in `process/tests.rs`):**
  - `listening_abstract_socket_is_found` is moved and keeps its assertions. Only its call is renamed.
  - New, `abstract_socket_listening_requires_listen_flag`. Each table is a header line plus the rows given.
    - The row `0000000000000000: 00000002 00000000 00000000 0001 01 4242 @latency-probe-7-0` (bound, not listening)
      → `false` for `latency-probe-7-0`.
    - The same row with flags `00010000` → `true`.
    - Adversarial: flags `00010000`, state `03` (connected) → `false`.
    - Adversarial: a listening row for `@latency-probe-7-01` → `false` for `latency-probe-7-0`. The prefix must
      not match.
- [ ] Write the new test against `socket_listed`. Run `cargo test -p jetty-latency-probe --lib abstract_socket`: it
      fails to compile.
- [ ] Implement, rename the call in `spike.rs`, and update the module doc's "the `/proc/net/unix` checks" if its
      wording names the old function. Run `cargo test -p jetty-latency-probe --lib target::`: 46 passed. That
      includes the spike launch tests, which bind a real listener. Show the new test failing once with the flags
      check dropped from `listening`, then restore.
- [ ] Untouched check, `scripts/check.sh`. Commit:
      `fix(jetty-latency-probe): the spike readiness check waits for a listening socket`. The body says what a
      bound, non-listening server used to cause (an early client, reported as `TargetExited`).

## Task 3: The kill order and a grandchild's death are pinned

- **Files:** Modify `src/target/process.rs`, `src/target/process/tests.rs`.
- **Interfaces:**
  - `fn kill_each(&mut self, mut kill: impl FnMut(&str, Child))`. Private. It calls `kill` once per child, last
    started first, and leaves `list` empty.
  - `fn kill_and_reap(_name: &str, mut child: Child)`. A free private fn: today's loop body, moved unchanged with
    its comment. It sends the group kill, falls back to `child.kill()`, then `child.wait()`.
  - `pub(super) fn kill_all(&mut self)` is `self.kill_each(kill_and_reap)`, with the same doc.
  - The module doc gains one sentence: a process that leaves its group (`setsid`) is out of the group kill's reach.
- **Tests (in `process/tests.rs`):**
  - `children_are_killed_last_started_first`. State: `Children { list: [("server", sleeper()), ("client",
    sleeper())] }`.
    - `kill_each` with a closure that pushes the name and then calls `kill_and_reap` records
      `["client", "server"]`.
    - `list` is empty afterwards.
    - A second `kill_each` records nothing.
    - Show it failing once with `.rev()` removed, then revert.
  - `a_group_kill_takes_the_grandchildren_too`. State:
    - A child built with `command(&CommandLine::new("sh", &["-c", "sleep 30 & echo $!; wait"]), &[])`, then
      `.stdout(Stdio::piped())`, then spawned. It is in its own group, as every child is.
    - `read_line` on its stdout gives the grandchild's pid. The `sleep` holds the pipe open too, so read one line,
      never to EOF.
    - `pidfd_open(Pid::from_raw(pid), PidfdFlags::empty())`.
    - Before: `poll` on the pidfd with a zero timeout reports it not readable (the grandchild is alive, which
      shows the test is not vacuous).
    - Then push the child into a `Children` and call `kill_all()`.
    - After: `poll` with a 5 s timeout returns 1 and `POLLIN`, so the grandchild has exited. It returns at once
      when it works; the 5 s bound only matters when it fails.
    - Show it failing once with the group kill replaced by `child.kill()` alone. The poll then times out after
      5 s. Then revert.
- [ ] Write both tests. Run `cargo test -p jetty-latency-probe --lib target::process`: they fail to compile
      (`kill_each`, `kill_and_reap`).
- [ ] Implement the seam. Run `cargo test -p jetty-latency-probe --lib target::`: 48 passed. Show each test
      failing as named, then revert.
- [ ] Untouched check, `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-latency-probe --no-deps`, `scripts/check.sh`.
      Commit: `test(jetty-latency-probe): a launch's children die client first, grandchildren too`.

## Task 4: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`; `git log --oneline <old-base>..main -- tools/jetty-latency-probe`
      and re-read each change against this plan's code. If the measure-split plan landed first, check that
      nothing here depends on `measure.rs`'s layout. Rebuild; run `scripts/check.sh` with every count, and the
      untouched check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling. Commit:
      `docs(plans): the latency probe lifecycle plan's ledger of rulings` (`Refs #9`).
- [ ] Land: `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`. Remove the worktree and the
      `plan/probe-lifecycle` branch.
- [ ] Comment on #9 with the landed sha:
      - the readiness check now needs the listen flag;
      - the kill order and the grandchild kill are tested (test names);
      - list the bullets that stay open.
- [ ] Report: the ledger, the counts, and Review Focus item 5's owner check, marked NOT MEASURED.

## Ledger of rulings

Base `e5d96da1`. Task 0: `scripts/check.sh` green (cargo tests Passed: 6203, Failed: 0, Ignored: 40; every script
test Failed: 0; `cargo deny` ok). `target::process`: 7 passed; `target::`: 45 passed. No commit touched
`src/target` since `260e250a`; every location the plan names matched.

1. The owner's session prompt added two #9 items this plan listed as out of scope: Task 3a, the pid-reuse window
   (`process.rs`), and Task 3b, Alacritty's user config (`alacritty.rs`). Both ran after Task 3. Cost if wrong:
   two revertable commits.
2. Task 3a: `check_alive` peeks with `waitid(EXITED | NOHANG | NOWAIT)` instead of reaping with `try_wait`. An
   exited child stays a zombie, so its pid, which is also its group id, stays reserved until `kill_and_reap`
   signals the group and reaps it. The status becomes a std `ExitStatus` through `ExitStatusExt::from_raw`, so
   `TargetError::Exited` keeps its type. Cost if wrong: the zombie lives until shutdown, where it is killed and
   reaped anyway.
3. Task 3b also passes `-o general.live_config_reload=false`. Alacritty 0.17's config watcher watches the config
   file's parent directory (`src/config/monitor.rs`), which for `/dev/null` is `/dev`. Measured here:
   `inotifywait -m /dev/` over 3 s saw 8,211 OPEN and 8,159 CLOSE_WRITE events on `null`. Cost if wrong: one
   redundant `-o` pair.
4. Task 1 added a one-line module doc to `process/tests.rs`, beyond the pure move. It follows `spike/tests.rs`.
5. The Task 3a review's minors were taken in `7ec8e7b2`:
   - stopped and continued statuses are encoded faithfully, not as a raw `0` (a success);
   - `start_sends_stderr_to_the_log_with_the_env_added` no longer reaps before the group kill;
   - the grandchild test puts its child in `Children` at spawn, so a panic cannot leak its `sleep 30` (Task 3's
     parked minor);
   - the status test was shown failing with `<< 8` dropped.

   `7ec8e7b2` is typed `test(...)` but also changes `exit_status`. It was left unreworded, because rewording
   rewrites history.
6. The final review's minors were taken in `093007dd`:
   - the live-reload doc names Alacritty 0.14 or later;
   - `path_socket_listening`'s doc points at `listening`;
   - `check_alive` borrows the list shared.

   Not taken: a local variable named `listening` in a test, and an untested stop or continue encoding, which
   is unreachable when only `EXITED` is requested.
7. A Task 3 gate run once failed `jetty-server`'s
   `upgrade_new::step_3_a_version_mismatch_restores_from_disk_with_blank_screens` ("server already running"). It
   passed alone and on a rerun. It is in another crate and was not reproduced at the merge base: NOT MEASURED.
8. Measured: the bundled Alacritty 0.17.0 on a private Xvfb, run with `-vv --config-file /dev/null -o
   general.live_config_reload=false -o cursor.style.blinking="Never" -e true`, exited 0. It logged
   `Configuration files loaded from: "/dev/null"` and no warning, error or unused-key lines. NOT MEASURED: Review
   Focus 5's live tests with a display (`cargo test -p jetty-latency-probe --test live -- --ignored
   --nocapture`), the owner's check.
