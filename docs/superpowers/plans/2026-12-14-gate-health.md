# Gate Health Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Flag for the owner (taken, vetoable):** #525 is closed by linting the probe's stub on Windows and macOS, which
> revises accepted ADR-0038 ("the dev tools … are not checked"). The issue offers this option itself. If the owner
> prefers the other option, Task 5 writes a comment beside the lint lines instead, and ADR-0038 stays as it is.

**Goal:** The landing pipeline cannot hang or leak its lock:
- every script suite and the whole gate are time-bounded;
- the git children of `land.sh` drop the landing lock;
- the script suites run in parallel;
- `check.test.sh` pins the gate's full step list;
- the probe's non-Linux stub is linted;
- the config watcher's debounce, symlink following and thread failure are tested without inotify or waits.

**Architecture:**
- `run-all.sh` starts every suite at once, each under `timeout`, and writes each suite's output to its own file.
  It reports in glob order once all have ended, and forwards INT/TERM/HUP to the suites. `timeout` gives each suite
  its own process group, which a terminal's Ctrl-C no longer reaches.
- `land.sh` defines a `git` shell function that closes fd 9, right after it takes the lock. It runs the gate under
  `timeout "$JETTY_GATE_TIMEOUT"` and forwards INT/TERM/HUP to it. Its interface, exit codes and `land: LANDED <sha>
  on main` line stay as they are, and a new test pins them.
- `check.sh` gains `-p jetty-latency-probe` in `portable`.
- `jetty-config`'s watcher splits into the following pieces. The real thread wires them to `mpsc` and `notify`.
  - `watch/burst.rs`: the debounce loop over an `Events` trait. A test scripts `Quiet` as the debounce step, with no
    clock.
  - `watch/target.rs`: `Target::follow` over a `DirWatch` trait, and a pure event filter.
  - A thread-spawn parameter.

**Tech Stack:** bash 5.3, GNU coreutils `timeout` and `flock`; Rust 1.100, edition 2024; `notify` 8.2.2 (Cargo.lock).
No new dependency.

**Spec:** the issues:
- #266: "wrap each suite in `run-all.sh` in a `timeout` … count a timeout as a failed suite. Then decide whether the
  whole gate gets a bound in `land.sh` as well."
- #270: git children of `land.sh` (`gc --auto` detaches, `core.fsmonitor` daemon) inherit fd 9 and hold the lock.
  The fix must come with "a test with a stand-in git that leaves a child behind".
- #267, the parallel half only: "run the suites in parallel in `run-all.sh` … the timeout-bounded tests in
  `land.test.sh` must stay reliable". The lighter refusal-case setup lives in `release-gate.test.sh`, which belongs to
  the bench-tooling plan.
- #271: "assert the whole stand-in cargo log against the expected ordered list of calls".
- #525: the probe joins the Windows and macOS lint lines, or a comment says why it stays out. Also,
  `cargo tree -p jetty-latency-probe --target x86_64-pc-windows-gnu -i pipewire` prints no match.
- #347: a seam ("an event source the tests can drive, and an injected clock or debounce step") for debounce and
  symlink re-targeting. Keep a small real-inotify test, and reach `WatchError::Thread` if the seam allows.
- #390, bullet 2 only: the feature comment at `check.sh:12-13` is stale.

**Binding:** `docs/engineering/standards.md` §2, §3 (deterministic tests, no sleeps as synchronisation), §1.1;
ADR-0052 (an adapter thread may read its own clock; the seam belongs to the adapter); `docs/rules/process/landing.md`.

## Already done (close or trim at landing)

- #390 bullet 3 (`QueueBudget`'s doc links private constants) was fixed by 3d45a6b5, which touches
  `crates/jetty-server/src/client.rs`: the doc at `client.rs:58-60` now names them as code text, and the gate's
  `cargo doc` step passes on `main`. Bullet 1 (ADR-0025) is not this plan's: no wave-1 plan owns ADR-0025, so it
  stays open on #390.
- #525's `cargo tree … -i pipewire` already prints "nothing to print" at aba7ddb1, and the stub already lints clean on
  both targets (`cargo clippy --target {x86_64-pc-windows-gnu,aarch64-apple-darwin} -p jetty-latency-probe` finishes
  in under 0.2 s). What #525 still lacks is a check that keeps it so.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #266 bounds | None. `grep -n timeout scripts/check.sh scripts/land.sh scripts/tests/run-all.sh` finds nothing. | (The triage session's recommendation, pending the owner's review of this plan.) Each suite runs under `timeout -k 10 300` (override `JETTY_SUITE_TIMEOUT`). `land.sh` bounds the gate at about 3× a cold gate: Task 0 measures it, and the default is rounded up to whole 5 min (override `JETTY_GATE_TIMEOUT`). A gate that times out exits 4, like a red gate, and the message names the variable. | Per-suite only: a hung cargo step still holds the lock until `JETTY_LAND_WAIT` (3600 s) expires in every other session. |
| A signal while a suite or gate runs | Ctrl-C reaches the gate: it is in the terminal's foreground group. | `timeout` puts its child in a new process group, so `land.sh` and `run-all.sh` trap INT/TERM/HUP and send TERM to their `timeout` children, which pass it on to their groups. | Ctrl-C on `land.sh` would leave an orphaned gate building, and an orphaned suite running. |
| #270 fix | Only the gate gets `9>&-` (`land.sh:74`). | Right after `exec 9>`, define `git() { command git "$@" 9>&-; }`. It covers every later git call and every child git starts (gc, fsmonitor, hooks), and writes no config. | `-c gc.autoDetach=false` covers gc only, not the fsmonitor daemon, and makes every landing wait for gc. |
| #267 parallelism | Suites run one after another (`run-all.sh:26-28`), and `$(…)` waits for every writer of the pipe. | Start all suites at once, with no job limit, each with output to `$tmp/<n>.out`, and `wait` on the pids. Report in glob order. | A job limit adds code for little gain: the run is bounded by its longest suite (`release-gate.test.sh`, about 10.5 s of the 33 s sequential run at aba7ddb1). |
| #525 option | The probe is in no lint line. ADR-0038:73-74 says dev tools are not checked. | Add the probe to `portable`, and revise ADR-0038 with a `## Revisions` entry. The check costs under 0.2 s and catches a Linux-only dependency that leaks out of the `cfg` table. | A comment only: the stub can rot unseen, which is what #525 reports. |
| #271 expected list | Absent. | The step skeleton is written literally in the test. The per-app clippy and tree lines come from the sandbox's `apps`, so a new app needs no test edit. | All literal: every new app fails `check.test.sh` until someone edits it. |
| #390 comment | It lists two features. | It states the rule instead of a list: the per-app builds lint code behind the `testing` and `conformance` features, which only tests and tools turn on. A list goes stale again. | Enumerate four or more features, and the comment rots with the next one. |
| #347 seam | Only real inotify, with 200 ms debounce waits and three 600 ms negative waits. | `Events::next(quiet_for)` returns `Event`, `Quiet` or `Closed`. A script plays the debounce step, so no clock is injected (the thread is an adapter, ADR-0052). Also a `DirWatch` trait for `follow`, a pure filter `concerns`, a `reloader` closure, and a `spawn` parameter for `WatchError::Thread`. | An injected clock: more plumbing for the same coverage, since `recv_timeout` is the only timing. |
| #347 real tests | Eight real tests, five of them with waits. | Keep three positive-only real tests with `WAIT` = 10 s. They return when the event arrives, so the bound costs nothing on a pass. | Keeping the negative waits leaves false passes and flakes under a loaded, parallel gate. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh gate-health` (`~/Solutions/jetty-gate-health`, branch
  `plan/gate-health`). Never commit on `main`.
- TDD. The gate, `scripts/check.sh`, is green before every commit. Report its counts (`Passed: N, Failed: 0` from
  run-all, and cargo's `test result` totals).
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits:
  - scopes `scripts` and `jetty-config`, plus `docs(adr)` and `docs(rules)`;
  - stage by path;
  - every commit carries `Refs #N` for each issue it serves.
- **Landing interface is frozen.** Every concurrent session uses `land.sh`:
  - unchanged: its usage, `JETTY_GATE` and `JETTY_LAND_WAIT`, the exit codes 0/2/3/4/5/6, `NOT LANDED` on stderr,
    and `land: LANDED <sha> on main` as the last stdout line;
  - additive only: `JETTY_GATE_TIMEOUT`, and the run-all knob `JETTY_SUITE_TIMEOUT`.
- **Allowed files.** `git diff --name-only main...HEAD` lists only these files; run it at every task:
  - `scripts/{land,check}.sh`;
  - `scripts/tests/{run-all.sh,run-all.test.sh,land.test.sh,check.test.sh,gui-check-raise.test.sh}`;
  - `crates/jetty-config/src/io/watch.rs` and `crates/jetty-config/src/io/watch/**`;
  - `docs/adr/0038-platform-capabilities.md`, `docs/rules/process/landing.md`, and this plan.

  This keeps the plan out of every other plan's paths:
  - bench-tooling owns `scripts/{release-gate,bench-*,perf-overnight,install-desktop,perf-latency}.sh` and their
    tests;
  - `crates/jetty-config/src/{lib.rs,schema/**,io/settings_file*}` is in flight on settings-profiles-editor;
  - `tools/**` belongs to the probe plans and vt-handoff;
  - everything else under `crates/` and `apps/` belongs to other plans.

  `gui-check-raise.test.sh` is owned by no plan. Its edit is additive (Task 2).
- Standards:
  - no `unwrap`/`expect` outside tests;
  - no sleep as synchronisation, in Rust or shell. Bounded blocking waits are allowed: a fifo read under
    `timeout`, `timeout 10 tail -s 0.1 --pid=P -f /dev/null`, or `recv_timeout`;
  - no intra-doc link from a public item to a private one.
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings".

## Review Focus

1. **A gate stopped mid-cargo** by `JETTY_GATE_TIMEOUT` or by a signal leaves no gate process alive, releases the
   lock, keeps `pre-land-backup/<branch>` and leaves `main` unmoved. Task 4's two tests pin this.
2. **Timing-sensitive suites under the parallel load:**
   - `land.test.sh`: `timeout 20`, `JETTY_LAND_WAIT=1`;
   - `gui-check-raise.test.sh`: its 0.2 s sleeps;
   - `bench-common.test.sh`: its polls.

   Task 2 removes gui-check-raise's sleeps and runs a stress loop. A flake in a suite this plan may not edit becomes
   an issue, and the suite is not edited.
3. **A suite that leaves a background process holding its stdout.** Today `$(…)` hangs on it. Task 2's test pins
   that run-all ends anyway.
4. **A slow but healthy gate on a loaded machine.** The default bound comes from a cold gate measured while other
   wave-1 sessions run. The timeout message names `JETTY_GATE_TIMEOUT`, so a session can raise it. Task 4 checks the
   message.
5. **An editor's save** (write, chmod, rename: several events) gives one reload, and dropping the `Watcher` mid-burst
   gives none. Task 6's scripted tests pin both.

---

## Task 0: Pre-flight and the cold gate

- [ ] Create the worktree. Its `target/` is empty, so the first gate is cold. Run `uptime; time scripts/check.sh` and
      record the wall time, the load average and the counts. Stop if the gate is red. **Cold gate time = this
      measurement.** Compute `JETTY_GATE_TIMEOUT`'s default as `ceil(3 × cold / 300) × 300` seconds and record it.
- [ ] Time each suite sequentially and the whole `bash scripts/tests/run-all.sh`, using `date +%s%N` deltas, and
      record them. At aba7ddb1 the run took 33 s; the longest suites were `release-gate` (10.5 s) and
      `perf-overnight` (6.4 s).
- [ ] `cargo test -p jetty-config --lib io::watch`: record the count and the time (9 passed, 1.00 s at aba7ddb1).
- [ ] `git log --oneline aba7ddb1..main -- scripts crates/jetty-config/src/io docs/adr/0038-platform-capabilities.md docs/rules/process/landing.md`.
      Read each listed diff against this plan, and record rulings.
- [ ] Re-locate, and record the results:
  - `grep -n 'for suite\|out="\$(' scripts/tests/run-all.sh`;
  - `grep -n 'exec 9\|9>&-\|^git \| git ' scripts/land.sh`;
  - `grep -n 'portable=\|conformance' scripts/check.sh`;
  - `grep -n 'dev tools' docs/adr/0038-platform-capabilities.md`;
  - `grep -n 'sleep 0.2' scripts/tests/gui-check-raise.test.sh`.

## Task 1: Each suite is time-bounded (#266, first half)

- **Files:** `scripts/tests/run-all.sh`, `scripts/tests/run-all.test.sh`.
- **Interface:**
  - `JETTY_SUITE_TIMEOUT` is a positive integer of seconds, default 300, and is read by run-all itself.
  - Any other value exits 2 with a message that names the variable. The value never reaches a suite: the scrub
    already ensures that.
  - Each suite runs as `timeout -k 10 "$limit" bash "$suite"`.
  - Exit 124 or 137 prints `<name>: timed out after <limit>s` and the suite's output so far. It counts as one failed
    suite.
- **Tests** (in `run-all.test.sh`, with the existing `stubs`/`stub`/`run` helpers):
  - `t_a_hung_suite_times_out_and_fails`:
    - stubs `one` (`Passed: 2, Failed: 0`) and `two` (`echo started; exec sleep 300`);
    - `JETTY_SUITE_TIMEOUT=1`;
    - expect rc ≠ 0, `two.test.sh: timed out after 1s`, `started` echoed, the final line `Passed: 2, Failed: 1`,
      and `$SECONDS` elapsed < 15.
    - Break: drop `timeout`. Wrap the run in `timeout 30`, so the failing case ends.
  - `t_a_suite_that_ignores_term_is_killed`: the stub `trap '' TERM; sleep 300 & wait` with the limit at 1 ends in
    under 15 s with a timeout line. Break: drop `-k 10`.
  - `t_the_suite_timeout_must_be_a_positive_integer`: each of `abc`, `0`, `-1` and `''` exits 2 and names
    `JETTY_SUITE_TIMEOUT`, and no suite runs. Use a stub that touches a marker file, which must not exist.
- [ ] Write the tests and run `bash scripts/tests/run-all.test.sh`: the three new tests fail as named.
- [ ] Implement, update run-all's header (the bound and the knob), run the suite and record the counts. Run the gate,
      then commit: `fix(scripts): each script suite runs under a timeout` (`Refs #266`).

## Task 2: Suites run in parallel (#267)

- **Files:** `scripts/tests/run-all.sh`, `scripts/tests/run-all.test.sh`, `scripts/tests/gui-check-raise.test.sh`.
- **Requirement:**
  - Start every suite in the background with stdin from `/dev/null` and stdout and stderr to its own file in a
    `mktemp -d` directory. run-all removes that directory on EXIT.
  - Collect each exit status with `wait <pid>`. Then report in glob order, with the same lines, counting rules and
    full output for a failing suite as today.
  - Trap INT, TERM and HUP: send TERM to every running `timeout` pid, wait for them, and exit 130.
- **gui-check-raise first:** `t_stop_accepts_trailing_slashes` and `t_stop_ends_only_the_sandboxs_processes`
  synchronise with `sleep 0.2` (lines 69, 71, 94, 96 at aba7ddb1).
  - Readiness: start each sleeper as `env XDG_RUNTIME_DIR=… bash -c 'echo ready >"$1"; exec sleep 60' _ "$fifo" &`,
    then read the fifo under `timeout 10`. Once it says `ready`, the environ holds the variable.
  - Death: `wait "$mine"` returns 143 (TERM), with no `kill -0` after a sleep.
  - The other sandbox's sleeper must still be alive (`kill -0`).
  - Show each changed test failing once with `--stop` disabled (`stop_sandbox` returns at once), then revert.
- **Tests** (in `run-all.test.sh`):
  - `t_suites_run_at_the_same_time`. Stubs `a` and `b` share two fifos, `ab` and `ba`, made by the test:
    - `a` writes `go` to `ab`, then reads `ba`;
    - `b` reads `ab`, then writes `go` to `ba`;
    - each fifo operation runs under `timeout 10`, and each stub prints `Passed: 1, Failed: 0` only if both its
      operations succeeded.

    In sequence, `a`'s write times out, so the test is red against Task 1's sequential loop. Expect rc 0 and
    `Passed: 2, Failed: 0`. The order is chosen so that the parallel run cannot deadlock: never both writing first.
  - `t_results_print_in_name_order`. Suite `a` blocks on a fifo that suite `b` writes, so `b` ends first. The
    per-suite lines still appear as `a…` then `b…`. Break: print on completion.
  - `t_a_background_child_holding_stdout_does_not_hang_the_run`. The stub is `sleep 300 & echo $! >"$D/bg.pid";
    echo "Passed: 1, Failed: 0"`. run-all ends in under 15 s with rc 0. Kill the recorded pid in the test. This is
    red today: `$(…)` waits for the pipe.
  - `t_a_signal_stops_the_running_suites`:
    - start run-all in the background on a stub that runs `echo $$ >"$fifo"; exec sleep 300`;
    - read the pid from the fifo under `timeout 10`, then `kill -TERM` run-all;
    - expect `timeout 10 tail -s 0.1 --pid=<suite pid> -f /dev/null` to return 0, and run-all's status ≠ 0.
    - Break: drop the trap.
  - The existing ten tests pass unchanged. The scrubbed-env test still finds no `GIT_*` or knob in `env.out`.
- [ ] gui-check-raise change, red then green. Commit: `test(scripts): gui-check-raise's stop tests wait on state, not
      on sleeps` (`Refs #267`).
- [ ] Write the run-all tests (red as named), implement, then run `bash scripts/tests/run-all.test.sh`.
- [ ] Stress: run `bash scripts/tests/run-all.sh` 20 times in a row, then 5 times while
      `cargo build --workspace --target-dir <scratch>` runs. Record every count line. Any red line is a flake:
  - a suite this plan owns is fixed here;
  - any other suite gets an issue, which is named in the ledger.
- [ ] Re-measure `run-all.sh` and warm `time scripts/check.sh` against Task 0's numbers. Run the gate. Commit:
      `perf(scripts): the script suites run in parallel` (`Refs #267`), with the before and after times in the body.

## Task 3: Git children of land.sh drop the lock (#270); the output line is pinned

- **Files:** `scripts/land.sh`, `scripts/tests/land.test.sh`.
- **Interface:** after `exec 9>"$lock"` (`land.sh:26`), `git() { command git "$@" 9>&-; }`. The calls before the
  lock are left alone.
- **Tests** (in `land.test.sh`, with `setup`, `branch_with_change`, `worktree`, `inside` and `STARTED` cleanup):
  - `t_a_git_child_does_not_keep_the_lock`. Setup is `setup lk3`, with two branches. A stand-in `$TMP/lk3/bin/git`
    runs the real git (`command -v git`, resolved before PATH changes) with `"$@"`, keeps its status, starts
    `sleep 300 >/dev/null 2>&1 </dev/null &`, appends `$!` to `$TMP/lk3/kids`, and exits with git's status. Steps:
    - land W1 with `PATH="$TMP/lk3/bin:$PATH" JETTY_GATE=true`;
    - add every pid in `kids` to `STARTED`, and assert that at least one is alive (`kill -0`), so the test isn't
      vacuous;
    - land W2 with `JETTY_LAND_WAIT=0 timeout 20`: both land, and `main:src/two.rs` exists.

    Red today (exit 2, "another landing holds").
  - `t_the_landed_line_is_the_last_stdout_line`. Land with `JETTY_GATE='echo from-gate'` and stderr to
    `/dev/null`. stdout is exactly two lines: `from-gate`, then `land: LANDED <head> on main`, where `<head>` is
    the worktree's 40-hex HEAD. A refused landing (`JETTY_GATE=false`) prints nothing on stdout and `NOT LANDED` on
    stderr.
    - Break: add `echo done` after the LANDED line.
    - Break: send the LANDED line to stderr.
- [ ] Write both tests and run `bash scripts/tests/land.test.sh`: the first fails, and the second fails under each
      break. Implement. The suite passes with its count +2. Run the gate. Commit:
      `fix(scripts): land.sh's git commands do not inherit the landing lock` (`Refs #270`).

## Task 4: The whole gate is time-bounded (#266, second half)

- **Files:** `scripts/land.sh`, `scripts/tests/land.test.sh`, `docs/rules/process/landing.md`.
- **Interface:**
  - `JETTY_GATE_TIMEOUT` is a positive integer of seconds. Its default is Task 0's number. It is validated next to
    `JETTY_LAND_WAIT`, before the lock; any other value exits 2 and names it.
  - The gate runs as `timeout -k 30 "$bound" bash -c "$gate" 9>&-`, in the background from `(cd "$top" && …)`, and
    land.sh `wait`s on it.
  - A trap on INT/TERM/HUP sends TERM to the `timeout` pid and waits again.
  - Status 124 or 137 → `fail 4 "gate timed out after ${bound}s (JETTY_GATE_TIMEOUT)"`. Any other non-zero status →
    `fail 4 "gate failed"`, as today.
  - The header's Env and Exit lines gain the variable.
- **Tests:**
  - `t_a_gate_past_its_bound_is_stopped_and_refused`:
    - `setup g10; branch_with_change feat` (the `refused` helper expects `plan/feat`); `JETTY_GATE="sh -c 'echo \$\$ >\"$TMP/g10/gate.pid\"; exec sleep 300'"`, `JETTY_GATE_TIMEOUT=1`,
      under `timeout 30`;
    - `refused 4 …`, and the output contains `JETTY_GATE_TIMEOUT`;
    - the gate pid is gone (`tail --pid` under `timeout 10`);
    - a second landing with `JETTY_LAND_WAIT=0 JETTY_GATE=true` lands.
    - Red before the change: the outer `timeout 30` fires, rc 124.
  - `t_a_signal_to_land_stops_the_gate`:
    - `setup g11; branch_with_change feat`; the gate writes `$$` to a fifo, then `exec sleep 300`;
    - land.sh runs in the background; read the fifo under `timeout 10`, then `kill -TERM` land.sh;
    - the gate pid is gone, land.sh exits with a non-zero status, `main` is unmoved, and the backup tag is kept.
    - Break: remove the trap. The gate survives, because `timeout` put it in its own group.
  - `t_the_gate_timeout_must_be_a_positive_integer`: `abc`, `0`, `-1` and `''` each exit 2 and name the variable.
    Extend `t_lock_wait_gives_up`'s loop, or add a sibling test.
- [ ] Write the tests (red as named), implement, run `bash scripts/tests/land.test.sh` and record the count.
- [ ] `landing.md`, two steps:
  - step 2: neither the gate nor the git commands land.sh runs inherit the lock;
  - step 7: a gate that runs past `$JETTY_GATE_TIMEOUT` (default about three cold gates) is stopped and exits 4.

  Add no numbers or dates (docs-and-rules). Keep `Enforced by` as it is.
- [ ] Run the gate. Commit: `feat(scripts): land.sh bounds the gate's run time` (`Refs #266`).

## Task 5: check.sh's steps are pinned; the probe stub is linted; the feature comment (#271, #525, #390)

- **Files:** `scripts/check.sh`, `scripts/tests/check.test.sh`, `docs/adr/0038-platform-capabilities.md`.
- **Test `t_the_gate_runs_every_step_in_order`** (it uses `sandbox`/`run`). The expected log, compared with `diff`:
  1. `fmt --check`
  2. `run-all`
  3. `clippy --locked --workspace --all-targets -- -D warnings`
  4. `clippy --locked -p <pkg> -- -D warnings` for each `pkg` of `apps` (source the sandbox's `install.sh` in a
     subshell)
  5. `tree --locked -p <pkg> -e normal` for each app except `server`
  6. the Windows clippy line, then the macOS clippy line, written literally as at aba7ddb1 (`check.sh:32-36`)
  7. `doc --locked --workspace --no-deps`
  8. `test --locked --workspace`
  9. `deny --locked check`

  Breaks, each against the worktree's real `check.sh` and each reverted:
  - delete the deny line;
  - swap the doc and test lines;
  - add a stray `cargo check --locked`.

  Each one fails the test.
- **#525:**
  - Append `-p jetty-latency-probe` to the expected Windows and macOS lines first. The test goes red.
  - Then add the probe to `portable`, with a comment beside it: off Linux the probe builds only its stub, and this
    keeps the stub and its `cfg`-gated dependency table compiling.
  - Green. `t_a_macos_build_break_fails_the_gate`'s package loop gains the probe.
  - Revise ADR-0038 per docs-and-rules:
    - the body at "The dev tools … are not checked" now says that `vt-diff` is not checked and the probe is;
    - add `; revised <date> (#525)` to the status line;
    - add a `## Revisions` entry quoting the replaced sentence.
- **#390:** rewrite `check.sh:12-13`'s parenthesis as the rule (see the decisions table). This changes a comment
  only.
- [ ] Red, then green, as above. `bash scripts/tests/check.test.sh` passes with its count +1. Then:
  - `cargo tree --locked -p jetty-latency-probe --target x86_64-pc-windows-gnu -i pipewire` prints no match;
  - record the macOS equivalent too;
  - run the gate.
- [ ] Commit, as two commits:
  - `test(scripts): check.test.sh pins the gate's steps and their order` (`Refs #271`);
  - `fix(scripts): the gate lints the latency probe's non-Linux stub` (`Refs #525 #390`), with the ADR revision.

## Task 6: The watcher's tests move out; debounce and thread start get seams (#347)

- **Files:**
  - Create `crates/jetty-config/src/io/watch/{tests.rs,burst.rs,burst/tests.rs}`.
  - Modify `crates/jetty-config/src/io/watch.rs`. At 431 lines, its tests move out first (standards: ~400 lines).
- **Step A, a pure move:** `#[cfg(test)] mod tests;`. Nine tests, the same names; only `use` lines change.
  `cargo test -p jetty-config --lib io::watch` reports 9 passed. Run the gate. Commit:
  `refactor(jetty-config): the watcher's tests load from their own file` (`Refs #347`).
- **Interfaces (`burst.rs`):**
  - `pub(super) enum Next { Event, Quiet, Closed }`.
  - `pub(super) trait Events { fn next(&mut self, quiet_for: Option<Duration>) -> Next; }`. `Quiet` is only
    possible when `quiet_for` is `Some`.
  - `impl Events for mpsc::Receiver<()>`: `None` maps to `recv`; `Some(d)` maps to `recv_timeout(d)`.
  - `pub(super) fn run(events: &mut impl Events, debounce: Duration, burst_end: impl FnMut() -> ControlFlow<()>)`.
    It waits with `None` for the first event, then asks with `Some(debounce)` until `Quiet`, then calls
    `burst_end`. `Closed` at any point returns without a call. `Break` returns.
  - In `watch.rs`, the thread body becomes `burst::run(&mut rx, DEBOUNCE, || …)`. The closure upgrades the weak
    handle (`Break` if it is gone), follows, then calls `on_change`.
  - `watch_with` takes `spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>`. The public paths pass
    a function that spawns the thread named `jetty-config-watch`.
- **Tests (`burst/tests.rs`):** a `Script` fake holds a `VecDeque<Next>` and records each `quiet_for`. It panics
  when it is exhausted, and when a script gives `Quiet` to a `None` ask.
  - `a_burst_of_events_ends_in_one_call`: `[Event, Event, Event, Quiet, Closed]` → 1 call. The asks are `[None,
    Some(D), Some(D), Some(D), None]`. Break: fire on every event.
  - `each_quiet_gap_ends_its_own_burst`: `[Event, Quiet, Event, Quiet, Closed]` → 2.
  - `closing_mid_burst_calls_nothing`: `[Event, Event, Closed]` → 0. Break: `Closed` mid-burst fires, then returns.
  - `a_break_ends_the_loop`: `burst_end` returns `Break`, so 1 call, and 2 script entries are left.
  - `the_receiver_maps_each_outcome`, with no sleep:
    - a queued send → `Event`;
    - nothing queued and `Some(Duration::ZERO)` → `Quiet`;
    - the sender dropped → `Closed`, for both asks.
- **Test (`watch/tests.rs`) `a_thread_that_cannot_start_is_its_own_error`:** a tempdir path and a spawner returning
  `Err(io::Error::other("no thread"))`. Expect `ConfigError::Watch { source: WatchError::Thread(_), .. }`, with
  Display containing `cannot start the reload thread`. Break: map the error to `Backend`.
- [ ] Red (it does not compile), then implement, then green.
- [ ] Run `cargo test -p jetty-config --lib io::watch`, `RUSTDOCFLAGS="-D warnings" cargo doc -p jetty-config
      --no-deps`, and the gate. Commit: `test(jetty-config): the watcher's debounce and thread start are tested
      without inotify` (`Refs #347`).

## Task 7: Symlink following and the event filter get seams; the real tests shrink (#347)

- **Files:**
  - Create `crates/jetty-config/src/io/watch/{target.rs,target/tests.rs}`.
  - Modify `watch.rs` and `watch/tests.rs`.
- **Interfaces (`target.rs`):**
  - `pub(super) trait DirWatch { fn watch_dir(&mut self, dir: &Path) -> bool; fn unwatch_dir(&mut self, dir:
    &Path); }`. `watch_dir` returns true if the directory is now watched. It is implemented for
    `notify::RecommendedWatcher`.
  - `Target` and `follow` move here unchanged, except that `follow` takes `&mut impl DirWatch`.
  - `pub(super) fn concerns(event: &notify::Event, name: &OsStr, target: Option<&OsStr>) -> bool` is today's filter
    closure body.
  - In `watch.rs`: `fn reloader(file: PathBuf, base: Settings, on_change: impl Fn(Loaded)) -> impl FnMut()` is
    today's closure in `watch`.
  - Check notify 8.2.2's `Event` constructors (`Event::new`, `add_path`) in its docs before writing tests.
- **Tests (`target/tests.rs`):** real symlinks in a tempdir (no watcher, no wait), with a `Dirs` fake that records
  `Watch(dir)` and `Unwatch(dir)` and has a `refuse` flag. The layout is copied from today's
  `watch_follows_a_retargeted_symlink`: `A/config.toml`, with targets under `B` and `C`.
  - `a_plain_file_needs_no_second_watch`: no calls.
  - `a_link_watches_its_targets_directory`: `[Watch(canon B)]`, and the name `real.toml`.
  - `a_retargeted_link_moves_the_watch`: `[Unwatch(B), Watch(C)]`.
  - `a_link_into_its_own_directory_drops_the_second_watch`: `[Unwatch(C)]`, and the name `other.toml`.
  - `a_dangling_link_drops_the_watch_and_the_name`: the name is `None`.
  - `following_an_unchanged_link_does_nothing`.
  - `a_refused_watch_is_retried_on_the_next_follow`: the first follow is refused, which records no dir; the second
    records `Watch(B)`. Break: record the dir before `watch_dir`.
  - `an_own_dir_reached_through_a_symlinked_directory_is_still_own`: `own_dir` is a link to the directory that holds
    the target, so there are no calls.
  - `only_the_file_and_its_target_concern_the_watch`:
    - false: `Access` on `config.toml`; `other.toml`; `config.toml.bak`; `crate::io::lock_path`'s lock file for the
      plain file and for the link (`B/.real.toml.jetty-lock`, the assertion moved from
      `watch_ignores_unrelated_files`); an event with no paths; `real.toml` once the target is `None`;
    - true: `Modify` on `config.toml`, `B/real.toml` while the target is `real.toml`, and an event with two paths
      where one matches.
    - Break: drop the `Access` check.
- **Tests (`watch/tests.rs`):**
  - `reloads_load_over_the_last_result` replaces `watch_reports_change` and
    `a_bad_save_after_a_good_one_keeps_the_good_values`. It drives `reloader` directly with `save` and a channel,
    and keeps those tests' values and assertions (`size_px` 30 → 20 → still 20 with `Some("font")` → 14).
  - The real tests kept are `watch_reports_atomic_rename_save`, `watch_creates_missing_dir_and_reports_new_file`, and
    `watch_follows_a_retargeted_symlink` minus its 600 ms negative tail. `WAIT` becomes 10 s.
  - Deleted, each now covered by a seam test above: `watch_changes_signals_a_write_and_a_rename_over`,
    `watch_ignores_unrelated_files` and `watch_follows_a_symlinked_file`.
  - No `recv_timeout` that expects nothing is left: `grep -n 'is_err()' crates/jetty-config/src/io/watch` finds no
    negative wait.
- [ ] Red, then implement, then green. Run `cargo test -p jetty-config --lib io::watch` and record the count and
      time against Task 0. Run `cargo doc`, check that every file is under 400 lines (`wc -l`), and run the gate.
      Commit: `test(jetty-config): symlink following and the event filter are tested without inotify`
      (`Refs #347`).

## Task 8: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`, then:
  - `git log --oneline <old-base>..main -- scripts crates/jetty-config docs/adr/0038-platform-capabilities.md docs/rules/process/landing.md`;
  - if bench-tooling landed, re-run the Task 2 stress loop (it changed suites run in parallel);
  - if settings-profiles-editor landed, re-run `cargo test -p jetty-config`.

  Rebuild, run `scripts/check.sh` with every count, and check the allowed-files list.
- [ ] Write "## Ledger of rulings" into this file:
  - the base sha;
  - the cold gate time, its load, and the chosen default;
  - the run-all and gate times before and after;
  - the watcher test times before and after;
  - each ruling.

  Commit: `docs(plans): the gate-health plan's ledger of rulings`.
- [ ] Retire the plan (specs-and-plans, Retiring). What shipped is already in its homes: run-all's and land.sh's
      headers, `landing.md`, ADR-0038, and the module docs of `watch.rs`, `burst.rs` and `target.rs`. Walk each
      section of this plan; each open item becomes an issue (for example, #267's `release-gate.test.sh` half if it
      is still open). `git grep -n 2026-12-14-gate-health` turns each live hit into plain text. Delete the file in a
      commit that names the ledger commit's sha.
- [ ] Land: `scripts/land.sh` from the worktree. It runs this branch's `land.sh`, which is the live check of the
      bound and the fd fix. It prints `land: LANDED <sha> on main`. Then:
  - verify with `git merge-base --is-ancestor <sha> main`;
  - run `flock -n <common dir>/jetty-land.lock true`, which must exit 0 at once.
- [ ] Issues:
  - close #266, #270, #271, #525 and #347 with `gh issue close N --comment "landed in <sha>: <one line>"`;
  - #267: close it if the bench-tooling plan's lighter refusal setup has landed (`gh issue view 267`); otherwise,
    comment that the parallel half landed in `<sha>` and the `release-gate.test.sh` half is left;
  - #390: comment that the check.sh comment landed in `<sha>` and bullet 3 was fixed by 3d45a6b5; ADR-0025 is left.
- [ ] Remove the worktree (`git worktree remove`, never `--force`) and the `plan/gate-health` branch. Report the
      ledger and the counts.

## Ledger of rulings

- **Base:** started on `280bf174`; rebased onto `main` at `82ca085e` before landing; the gate after the rebase ran 159 s, with run-all `Passed: 251, Failed: 0` and cargo 6109 passed, 0 failed, 40 ignored (settings-profiles-editor had landed
  `jetty-config` changes; `cargo test -p jetty-config` re-run after the rebase). bench-tooling had not landed, so the
  Task 2 stress loop was not repeated.
- **Cold gate (Task 0):** 433 s, green, with the 1-minute load average rising from 9.2 to 37 (other wave-1 sessions
  building). `JETTY_GATE_TIMEOUT` default = ceil(3 × 433 / 300) × 300 = **1500 s**.
- **run-all, before → after:** sequential 58.8 s at Task 0 (load ~35); measured interleaved on one tree, sequential
  74.6 s and 71.2 s against parallel 24.4 s and 15.1 s (load 18-46). Warm `scripts/check.sh` back to back: 151.8 s
  sequential, 93.9 s parallel.
- **Watcher tests, before → after:** `cargo test -p jetty-config --lib io::watch` 9 passed, finished in 1.00 s →
  20 passed (5 burst, 9 target, 6 watch), finished in 0.40 s.
- **Stress (Task 2):** 20 runs in a row, all `Passed: 243, Failed: 0`. Under a looping `cargo build --workspace`, 4 of 5
  passed and 1 gave `Passed: 242, Failed: 1`: `release-gate.test.sh`'s `t_sigint_stops_and_keeps_partial_results`,
  filed as #592 (the same sleep-poll pattern in `bench-common.test.sh` is noted there).

Rulings (deviation or decision — why — cost if wrong):
- R1: "the existing ten tests" read as every existing run-all test (11 at the start) — the plan miscounted — none.
- R2: run-all backgrounds a simple command, so `$!` is the `timeout` pid (`env -i … timeout …&`), never a backgrounded
  function — a subshell pid would orphan the suite on a signal — an orphaned suite on Ctrl-C.
- R3: land.sh backgrounds `(cd "$top" && exec timeout …) &`; the explicit `exec` makes `$!` the `timeout` — same reason
  — an orphaned gate on a signal.
- R4: a suite that itself exits 124 or 137 still reads as timed out in run-all, and stock macOS has no `timeout` —
  plan-mandated; the macOS port comes later — a misleading message.
- R5: the release-gate flake belongs to bench-tooling's suite: filed #592, suite unedited — a rare red gate under
  heavy load until #592 is fixed.
- R6: gui-check-raise's red runs wait out its 60 s sleeper — bounded, and only on a regression — a slow red.
- R7: bash may reap a finished suite before run-all's `wait` reaches it, leaving a stale pid for the trap — needs a
  signal in that window plus pid reuse (pid_max 4194304) — one stray TERM.
- R8: a gate run hit `jetty-ui`'s `a_silent_upgrade_leaves_the_overlay_after_its_bound` under load — already #583;
  the re-run was green — none.
- R9: the #270 test's "a child is alive" check also counts pre-lock children; the landing of W2 with
  `JETTY_LAND_WAIT=0` carries the discrimination — none.
- R10: a signal while the gate runs exits 4 ("stopped by a signal while the gate ran") — exit codes are frozen and 4
  already means "the gate did not pass" — a caller tells signal from red gate only by the message (documented in
  land.sh's header, R18).
- R11: the gate's stdin is `/dev/null` (a background job) — `check.sh` reads no stdin — an interactive `JETTY_GATE`
  override cannot prompt.
- R12: `kill -9` of land.sh leaves the gate running until its bound (the lock is released: `timeout` has fd 9 closed);
  no HUP or 137 test — inherent to the process-group design; HUP shares TERM's trap line; a 137 test costs 30 s — a
  stray gate for up to 25 min after a `kill -9`.
- R13: `started=$SECONDS` moved before the fork, with no red test — the race is a few ms at a whole-second boundary —
  none measurable.
- R14: Task 5's ADR "Why" clause and the 123-column `portable=` line were fixed in the final fix wave — one gate run —
  none.
- R15: the watcher thread's "watcher already dropped" `Break` branch stays untested — unchanged from the old loop;
  drop mid-burst is pinned through `Closed` — a regression in that branch goes unseen.
- R16: `#[cfg(unix)]`-only helpers in `watch/target/tests.rs` are not gated — `jetty-config` does not build for
  Windows today (pre-existing `io/write.rs` E0432) and is not in the portable lint lines — two dead-code warnings at
  the Windows port.
- R17: run-all ends what a suite leaves behind (TERM to the suite's group); land.sh does not — a process outliving the
  gate is allowed there (an existing test pins it); only the lock matters — a gate's leftover keeps running.
- R18: = R10, documented in land.sh's header.
- R19: run-all does not mirror land.sh's "ran its whole bound" guard — suites end with exit 1 — a misleading message.
- R20: run-all's group TERM after `wait` could in principle hit a reused group id — needs a `setsid` onto the freed pid
  within microseconds — one stray TERM.
- Owner flag, taken as the plan proposed: #525 is closed by linting the probe's stub (ADR-0038 revised), not by a
  comment.
