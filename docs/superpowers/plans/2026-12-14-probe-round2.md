# Latency Probe Round 2 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** one decision changes an accepted ADR. Task 10 revises ADR-0013: the gate also fails when the capture
drops more than 5% of a side's samples in frames (#7), and `--refresh-hz` defaults to the negotiated rate (#10). The
plan takes both (reasons in the table). If the owner overrules, the cost is one constant and one `Option`. No new
dependency. The rustix `pty` feature is turned on for the probe's tests only.

**Goal:** `compare` can no longer pass while the keys go to the probe's own terminal (#8). Targets die with the probe,
even under `SIGKILL` (#8, #9). A cancel, `SIGHUP` or stalled target ends cleanly: exit 130 after `SIGHUP`, and the
samples taken before a stall are kept (#9). The gate counts dropped frames and uses the real refresh rate (#7, #10).
The CLI refuses typos and bad CSV paths before the share dialog (#10). The remaining small hardening items are done
(#7, #8, #11).

**Architecture:** All in `tools/jetty-latency-probe`, except one new safe helper in `jetty-platform`:
`die_with_parent`, a `pre_exec` hook that sets `PR_SET_PDEATHSIG`. It is the one new `unsafe` item, inside the
crate's existing exception. The probe's library gains `tty::EchoOff` (rustix termios) and `probe::Calibrated`, and
`gate` gains `Measured` and `refresh_rate`. The binary's printing moves to `linux/print.rs`, which never panics on a
closed stream. `scripts/perf-latency.sh` passes `--refresh-hz` only when `REFRESH_HZ` is set.

**Tech Stack:** Rust 1.100, edition 2024. Crates already in use: `rustix` 1 (`process`, `termios`; plus `pty` in the
probe's dev-dependencies), `tempfile`, `ashpd` 0.14, `pipewire` 0.10. Bash for the script and its suite.

**Spec:** the issues, paraphrased; the latest comments decide what is still open.
- #8: calibration can lock onto the probe's own terminal, which echoes `.`. Comment 1: so `compare` can PASS without
  having measured Jetty; turning off ECHO makes both sides fail with `NothingChanged`. Comment 2: `SIGQUIT`/`SIGKILL`
  leave the targets running; `PR_SET_PDEATHSIG` needs `pre_exec` (unsafe). Also open: a `RoundsDisagree` failure
  types up to 18 keys; the fake's `current()` stamps a stale `captured_at`; no cancel is tested mid-run; a
  `Calibrated(Region)` newtype; `RegionTooLarge` says 5% whatever the limit; `Region::union` overflows, `overlaps`
  is true for a zero-area region, and `diff_bbox` maps an impossible `try_from` failure to `None`.
- #9 (the comments of cd7a3470 and ad473484 list what is open): a spike window outliving its shell; `SIGHUP` gives
  exit 101, not 130; `TargetUnresponsive` drops the block's partial samples and may leave one `.`; the live tests
  install no signal handler; no test cancels in the middle of a block.
- #7: the gate ignores the eviction count. Each frame is copied twice. The stride fallback. A bad or zero-size format
  is ignored silently. A size or pixel-format change mid-run makes one spurious sample. PTS timestamps. `maxFramerate`
  has been tested on KWin only.
- #10: `--refresh-hz` defaults to 60; `--csv` is created only after the run; in `compare` an unknown spec runs as a
  shell command; the FAIL output does not say that plausibility uses the successful samples' median.
- #11: an existing state folder is not tightened to 0700; `portal_error` and the uinput hint are untested; `stats`
  has an `#[allow]` and no n = 1 test; `scripts/perf-latency.sh` was never run through `shellcheck`.

**Binding:** `docs/engineering/standards.md` §1.1 (OS APIs; a tool may make its own), §2 (`unsafe` only in
`jetty-platform`, each block with `// SAFETY:`), §2's tool rules (line 86); ADR-0013, ADR-0038, ADR-0054.

## Already done (close or trim at landing)

- #9, spike window: the spike server exits when its shell exits. `start_session` drops the slave
  (`spike/server/src/run.rs:75`), and `core_loop` returns on `PtyClosed` (`:170-178`). `check_alive` checks every
  child (`target/process.rs:155-170`), so the server's exit is reported as `TargetExited`. Measured 2026-12-14:
  `timeout 5 spike/target/release/spike-server --socket probe-plan-check-$$ -- sh -c 'exit 0'` exited 0 at once
  (124 would mean a hang). Task 0 runs it again.
- #9, "may leave one `.`": every block types into a fresh `cat > /dev/null` (`target.rs:31`) that is stopped on every
  path (`measure/block.rs:79-87`). A stray `.` dies with it.
- #9's comment on `scripts/bench-idle-mem.sh`: fixed by 5b8e216b (`scripts/bench-common.sh:19` `ALACRITTY_ARGS`, used
  at `bench-idle-mem.sh:309`).
- #11, `O_NOFOLLOW`: `save_token_at` writes through `jetty_platform::replace_file` with `OnSymlink::ReplaceLink`
  (`token.rs:80-86`).
- #8, "a change in step with typing": a documented limit (`probe.rs` `calibrate` doc; ADR-0013, "Known limit").
- #10, "running the gate against Jetty is #3": a pointer only. #3 stays open.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #8 targets outliving a killed probe | Only `Children`'s drop kills them | `jetty_platform::die_with_parent` (triage D6): every child gets `SIGKILL` when the thread that spawned it ends. `command()` (`process.rs:79-87`) applies it to every target. | `unsafe` in the probe crate breaks the workspace's `forbid`. A watcher process doubles the processes and has a lifecycle of its own. |
| #8 the probe's own terminal | Echo on | `tty::EchoOff` on `/dev/tty` while measuring, from after the dialog until the measurement ends. Its drop flushes typed input and restores the settings. `SIGKILL` leaves echo off; `--help` says to run `stty echo`. | Stdin only misses runs with stdin redirected. Turning echo off for the whole run also covers the dialog, where the terminal may be needed. |
| #9 live tests' signal handler | None | None. A Ctrl-C ends the test process, and Task 3's death signal takes every target with it. | `ctrlc` handlers are process-wide and can be set only once per test binary. |
| #9 `TargetUnresponsive` | Samples dropped | The error carries the samples, the last timeout included. The block writes them to the trace, reports them as `Sampled`, and still fails. | Discarding them loses the trace of exactly the stall worth debugging. |
| #7 eviction limit | Counted, not gated | `GateFailure::FramesDropped` when evictions > 5% of the side's samples (`MAX_EVICTED_PERCENT`). One eviction can delay at most one sample by a frame, so this is the timeouts' budget. | A fraction of the expected frames needs a delivered-frame counter that depends on the rate. A fixed count ignores the run's length. |
| #7 copies | `to_vec`, then a copy into `last` (`queue.rs:149-160`) | `Frame.data: Arc<[u8]>`. The producer copies once; `last` shares the pixels. | Keeping only the newest drained frame still copies every frame that `next_frame` returns. |
| #7 stride fallback | Unset → `width * 4` (`stream.rs:274-277`) | Kept. `size / height` misreads a buffer whose last row omits padding, which `frame_bytes` accepts (`last_row_may_omit_padding`). Example: stride 32, row 16, 4 rows: 112 / 4 = 28. | A wrong stride read silently as a right one. |
| #7 bad format | Ignored (`stream.rs:169-179`), then a 10 s `NoFormat` | Fail at once: `SourceError::BadFormat(reason)`. | The generic timeout, as today. |
| #7 size change | Read as a change | A frame of another size becomes the reference, never a sample (`wait_for`). A pixel-format change stays a documented limit, because `Frame` carries no format. | One spurious sample per resize. |
| #10 refresh rate | 60 by default (`linux.rs:113`) | `--refresh-hz` is optional. Without it, the negotiated rate is used; with neither, an error that names the flag. `perf-latency.sh` passes the flag only when `REFRESH_HZ` is set. `release-gate.sh` still requires it. | A lenient gate on fast monitors (#10's own case). |
| #10 `compare` specs | An unknown word runs as a command (`target.rs:129-134`) | Presets by name; a command only as `cmd:<command>`; anything else is refused before the dialog. | Printing the interpretation shows a typo only after the dialog and the settle. |
| #10 `--csv` | Created after the run (`linux.rs:258-266`) | A temp file beside the path is created before the dialog and renamed into place at the end. On failure the temp file is removed, so an existing CSV is never truncated. | Creating the CSV first truncates an existing file on any failure. |
| #9 `SIGHUP` | `println!` panics on the dead tty: exit 101 | All binary output goes through `say!`/`say_err!`, which drop write errors. | Restoring `SIGPIPE` gives 141 and covers only pipes, not EIO. |
| #8 18 keys | Bound unstated | Kept. Every key showed a change. `calibration_attempts`' doc states the bound: attempts × rounds × 2. | Fewer retries fail more runs on a busy screen. |
| #11 shellcheck | Never run | Run it if installed. No container image is pulled (network use is the owner's call, as in #492). | – |

## Global Constraints

- Worktree: `scripts/new-worktree.sh probe-round2` (`~/Solutions/jetty-probe-round2`, branch `plan/probe-round2`).
  `cd` into it or use absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit
  on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0").
  - A full gate takes up to an hour on this shared machine. Between commits inside a task, run the touched crates'
    tests, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo fmt --check` and
    `RUSTDOCFLAGS="-D warnings" cargo doc -p <crate> --no-deps`.
  - Run the full gate at each task's end. `land.sh` runs it again.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-latency-probe`, `jetty-platform`, `scripts`, `adr`, `plans`). Stage by
  path; every commit carries `Refs #N`.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation. Waits are a child's `wait`, a bounded `poll` on a
  pidfd, or `recv_timeout`.
- Never let a test reach the owner's desktop. Every `tests/cli.rs` run sets
  `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/bus` and a temp `XDG_STATE_HOME`, so the portal can never open.
- Shared files, edited additively (on a rebase conflict keep both sides): `crates/jetty-platform/src/lib.rs` (one doc
  bullet, one clause in the `unsafe` sentence, one `pub use`), `crates/jetty-platform/src/unix.rs` (one `mod` line).
- **Untouched.** At every task, each of these holds:
  - `git diff --stat main...HEAD -- crates apps scripts docs` names only `crates/jetty-platform/src/lib.rs`,
    `crates/jetty-platform/src/unix.rs`, `crates/jetty-platform/src/unix/parent_death.rs`,
    `scripts/perf-latency.sh`, `scripts/tests/perf-latency.test.sh`, `docs/adr/0013-wayland-latency-probe.md` and
    this plan.
  - `git diff main...HEAD -- tools ':!tools/jetty-latency-probe'` prints nothing.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into "## Ledger of rulings" at the end.

## Review Focus

1. **A probe killed by `SIGKILL` mid-block.** Its targets die (Tasks 2 and 3 pin it at the thread and the process
   level). Echo stays off on its terminal, and `--help` says so. A `--cmd` whose `sh` forks its terminal instead of
   `exec`-ing it leaves that terminal running; the `process.rs` module doc says so. End to end: NOT MEASURED.
2. **`SIGHUP` during a run** must end with exit 130 and cleanup. Task 10 pins the non-panicking output with a closed
   stdout. The path through the devices needs a display: the owner's live run.
3. **A compositor that reports no frame rate.** Without `--refresh-hz`, `compare` fails after the dialog, and the
   message names the flag. `refresh_rate`'s test pins the choice.
4. **Fast capture at 4K.** The new eviction check may fail runs that used to pass. The summary already prints each
   side's count. Whether 5% is right is measured in the owner's run (#482), not here.
5. **A resize mid-run** makes the region stale. Samples then time out, and sampling stops after 5 in a row
   (`a_resized_frame_is_never_a_sample` pins the first half).

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts, plus
      `cargo test -p jetty-latency-probe` and `cargo test -p jetty-platform --lib unix::`.
- [ ] `git log --oneline f40bc55b..main -- tools/jetty-latency-probe crates/jetty-platform/src/lib.rs
      crates/jetty-platform/src/unix.rs scripts/perf-latency.sh docs/adr/0013-wayland-latency-probe.md`. Read each
      diff, and adjust the tasks with a ruling.
- [ ] Re-locate every file:line this plan cites:
      - `wc -l` on `probe.rs gate.rs frame.rs capture/stream.rs target.rs linux.rs measure/block/tests.rs`;
      - `grep -n` for: `fn parse`, `refresh_hz`, `File::create`, `TargetUnresponsive(`, `RegionTooLarge(`,
        `fn evaluate`, `fn check_target`, `fn remember`, `info.parse`, `DirBuilder`, `cast_precision_loss`,
        `fn command`, `Instant::now()` in `probe/fakes.rs`.
- [ ] Confirm the APIs in the locked crates (`cargo tree -i rustix@1 -p jetty-latency-probe`, then the registry
      source). They are named as this plan uses them:
      - `rustix::process::{set_parent_process_death_signal, getppid, getpid}`;
      - `rustix::termios::{tcgetattr, tcsetattr, tcflush, OptionalActions, QueueSelector, LocalModes}`;
      - `rustix::pty::{openpt, grantpt, unlockpt, ptsname}` (feature `pty`);
      - `ashpd::zbus::names::OwnedInterfaceName`.
- [ ] Re-run the spike check from "Already done" against the main checkout's
      `spike/target/release/spike-server`, if it exists; otherwise record NOT MEASURED. Record
      `command -v shellcheck`.

## Task 1: Files split before they grow (pure moves)

- **Files:**
  - Tests move out: `src/probe.rs` → `src/probe/tests.rs` (the `#[cfg(test)] pub(crate) mod fakes;` line stays),
    `src/gate.rs` → `src/gate/tests.rs`, `src/frame.rs` → `src/frame/tests.rs`, `src/capture/stream.rs` →
    `src/capture/stream/tests.rs`, `src/target.rs` → `src/target/tests.rs`.
  - `src/linux.rs`'s printing (`print_identity`, `note_rounding`, `print_progress`, `print_summary`, `chain`,
    `cancelled`) moves to `src/linux/print.rs`.
- **Requirement:** names and assertions unchanged; only `mod`/`use` lines change. The lib test count is equal before
  and after: `cargo test -p jetty-latency-probe --lib -- --list | grep -c ': test$'`.
- [ ] Move, count, untouched check, `scripts/check.sh`. Commit `refactor(jetty-latency-probe): tests and the
      binary's printing move to their own files` (`Refs #7 #8 #9 #10`).

## Task 2: A child that dies with its parent (jetty-platform, #8)

- **Files:** create `crates/jetty-platform/src/unix/parent_death.rs` (with its tests); `unix.rs` (one
  `#[cfg(target_os = "linux")] pub(crate) mod parent_death;`); `lib.rs`:
  - a doc bullet "Dying with the parent (`unix/parent_death.rs`, Linux): [`die_with_parent`]";
  - the `unsafe` items sentence names its `pre_exec` hook;
  - `#[cfg(all(unix, target_os = "linux"))] pub use unix::parent_death::die_with_parent;`.
- **Interface:** `pub fn die_with_parent(cmd: &mut Command) -> &mut Command`.
  - It reads `getpid()` and registers a `pre_exec` hook. This is the item's `#[allow(unsafe_code)]`, with a
    `// SAFETY:` comment: the hook only makes two system calls, allocates nothing and touches no lock.
  - In the child, the hook calls `set_parent_process_death_signal(Some(Signal::KILL))`. If `getppid()` is then not
    the pid read earlier, the parent died first: it returns `Err(Errno::SRCH.into())`, so the spawn fails and
    nothing is orphaned.
  - Its doc states the limits:
    - the parent is the *thread* that spawns, so spawn from a thread that outlives the child;
    - the child's own children are not covered;
    - the setting is cleared on exec of a set-user-ID binary.
- **Tests:**
  - `a_child_dies_with_the_thread_that_started_it`. A `std::thread` spawns `sleep 30` through the helper and returns
    the `Child`; the thread ends. Then `child.wait()` gives `status.signal() == Some(9)`. `spawn` returns only after
    `exec`, so the hook has run before the thread can end.
  - `a_child_dies_with_the_process_that_started_it`. Use the re-exec pattern of `both_streams_go_to_the_file`
    (`unix/process.rs`), with env `JETTY_PLATFORM_PARENT_DEATH_CHILD`.
    - The child run spawns `sleep 30` through the helper, prints `pid=<n>`, then blocks reading its stdin.
    - The test reads lines until `pid=`. libtest's own lines come first.
    - It opens a pidfd on the pid. A zero-timeout `poll` shows it alive.
    - It `kill`s the child run and waits it. A `poll` of at most 5 s shows the sleep gone.
    - On failure, signal the sleep through its pidfd, so nothing outlives the test.
  - Break: drop the `prctl` call. Both fail: the first gets a clean exit after 30 s, the second times out.
- [ ] Red, implement, break, `scripts/check.sh`. Commit `feat(jetty-platform): a child can die with the thread
      that started it` (`Refs #8`).

## Task 3: The probe's children die with it (#8, #9)

- **Files:** `src/target/process.rs` (`command()` calls `jetty_platform::die_with_parent`; module doc),
  `src/target/process/tests.rs`, `tests/live.rs`.
- **Requirement:**
  - Every target starts through `command()`, so all of them get the death signal.
  - The module doc names the forking `--cmd` limit (Review Focus 1).
  - `tests/live.rs`'s doc on the gate test (lines 119-120) loses "installs no signal handler … can orphan". It now
    says that a Ctrl-C on `cargo test` takes the launched terminals down.
- **Test:** `a_child_dies_with_the_thread_that_started_it`. On a thread, `sleeper()` (`target/test_support.rs`,
  through `command()`) returns its `Child`; after the thread ends, `wait` reports signal 9. Break: remove the call
  from `command()`.
- [ ] Red, implement, break, `scripts/check.sh`. Commit `fix(jetty-latency-probe): a killed probe takes its targets
      with it` (`Refs #8 #9`).

## Task 4: Echo is off on the probe's terminal while it measures (#8)

- **Files:**
  - create `src/tty.rs`; `src/lib.rs` (`pub mod tty;`, and the crate doc's module list);
  - `Cargo.toml`: `rustix = { workspace = true, features = ["pty"] }` under the Linux dev-dependencies;
  - `src/linux.rs`: `run` and `compare` hold the guard from after `Devices::open` until the measurement returns. A
    failure only warns. `AFTER_HELP` adds: "if the probe is killed, `stty echo` turns echo back on";
  - `src/measure.rs`'s module doc (lines 23-28) says that keys reaching the probe's own terminal now fail
    calibration.
- **Interfaces:**
  - `pub struct EchoOff`, holding the tty `OwnedFd` and the saved `Termios`.
  - `EchoOff::on(tty: OwnedFd) -> io::Result<Option<Self>>`: `Ok(None)` when `tty` is not a terminal (`ENOTTY`).
    Otherwise it saves the settings and clears `LocalModes::ECHO` only (`ICANON`, `ISIG` stay).
  - `EchoOff::controlling_terminal() -> io::Result<Option<Self>>` opens `/dev/tty` (`O_RDWR | O_NOCTTY`).
    `ENXIO`/`ENODEV`/`ENOENT` give `Ok(None)`.
  - `Drop`: `tcflush(Input)`, then `tcsetattr(Now, saved)`; errors are dropped. A hung-up tty gives `EIO`.
- **Tests (in `tty.rs`; a pty pair from `openpt`/`grantpt`/`unlockpt`/`ptsname`, the slave opened with
  `O_NOCTTY`):**
  - `echo_is_off_while_held_and_restored_after`: ECHO is set before. While the guard is held, ECHO is clear and
    ICANON and ISIG are kept. After the drop, the local modes equal the saved ones.
  - `typed_input_is_discarded_when_released`: the master writes `"..\n"` while the guard is held. After the drop, a
    non-blocking read of the slave gives `WouldBlock`.
  - `a_pipe_is_not_a_terminal`: `on(pipe reader)` gives `Ok(None)`.
  - Breaks: `Drop` restores nothing (the first test fails); `Drop` skips the flush (the second fails).
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit `fix(jetty-latency-probe): keys that reach the probe's own
      terminal no longer calibrate` (`Refs #8`).

## Task 5: Region arithmetic (#8)

- **Files:** `src/frame.rs`, `src/frame/tests.rs`.
- **Requirement:**
  - `union` saturates (`saturating_add`), as `overlaps` already does.
  - `overlaps` is false when either region has zero area.
  - `diff_bbox` counts columns as `u32` (`(0..a.width).zip(..)`, `rev()` for the last), so no `try_from` remains.
- **Tests:**
  - `union_saturates_at_the_edge`: `{x: u32::MAX - 1, y: 0, w: 5, h: 1}.union(&{x: 0, y: 0, w: 1, h: 1})` equals
    `{x: 0, y: 0, w: u32::MAX, h: 1}`. Today it panics on overflow in a test build.
  - `a_zero_area_region_overlaps_nothing`: `{5, 5, 0, 3}` and `{5, 5, 3, 0}` against `{0, 0, 10, 10}` are false
    both ways. `region_overlap_and_union` still passes.
  - `diff_bbox` is pinned by `two_changes_give_enclosing_box`. Break: drop the `rev()`.
- [ ] Red, implement, break, `scripts/check.sh`. Commit `fix(jetty-latency-probe): region arithmetic cannot overflow
      or overlap with nothing` (`Refs #8`).

## Task 6: Calibration hardening (#8, #7's size change)

- **Files:** `src/probe.rs`, `src/probe/error.rs`, `src/probe/fakes.rs`, `src/probe/tests.rs`, `src/frame.rs`
  (`pub fn same_size(&self, other: &Frame) -> bool`), `src/measure/block.rs`, `src/measure.rs` (doc), `src/lib.rs`
  (re-export).
- **Interfaces:**
  - `#[derive(Clone, Copy, Debug, PartialEq, Eq)] pub struct Calibrated(Region)`, its field private.
    - `pub fn region(&self) -> Region`.
    - `#[cfg(test)] pub(crate) fn assumed(region: Region) -> Self`, for tests that sample without calibrating.
    - `calibrate() -> Result<Calibrated, ProbeError>`. `sample`, `sample_while` and `sample_timed` take
      `Calibrated`.
  - `ProbeError::RegionTooLarge { percent: f64, max_percent: f64 }`:
    `"calibration: changed region covers {percent:.1}% of the screen (max {max_percent:.1}%)"`.
  - `wait_for`: a frame that is not `same_size` as the reference becomes the reference and is never offered to
    `matches`.
  - `FakeSource::current` stamps the newest drained change's `at`, else the tick's stamp, else the stamp last
    returned by either method (a new `FakeScreen` field).
  - `FakeScreen.cancel_at_tap: Option<(usize, Arc<AtomicBool>)>`: the tap at that index sets the flag after it is
    typed.
  - `MeasureOptions::calibration_attempts`' doc states the bound: attempts × `calibration_rounds` × 2 keys, 18 by
    default, each of which showed a change.
- **Tests (`probe/tests.rs`; the probe state as in `cancel_stops_sampling`):**
  - `an_idle_fake_current_keeps_the_last_stamp`. Delay 7 ms; tap `Dot`; `next_frame(1 s)` returns the change
    stamped `t0 + 7 ms`. Two `current()` calls then both carry that stamp. Break: stamp `Instant::now()` again.
  - `a_cancel_mid_sampling_stops_before_the_next_key`: `cancel_at_tap: Some((2, flag))`, 6 samples →
    `Err(Cancelled)`, log `[Dot, Backspace, Dot]`.
  - `a_cancel_mid_calibration_stops_before_the_next_round`: `Some((1, flag))` → `Err(Cancelled)`, log
    `[Dot, Backspace]`. Break for both: drop `check_cancel` from the loops.
  - `a_resized_frame_is_never_a_sample`.
    - State: a `ScriptedSource` and `ScriptedKeyboard` in the test file, sharing the last tap's instant.
    - After each tap the source delivers two frames: one (WIDTH+8)×HEIGHT, stamped tap + 1 ms; then one of that
      size with `SPOT` changed, stamped tap + 6 ms.
    - One sample → 6 ms. Break: drop the size check, which gives 1 ms.
  - `region_too_large_names_the_configured_limit`: `max_region_fraction: 0.10`, the state of
    `calibration_rejects_large_region` → the message ends `(max 10.0%)`.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit `fix(jetty-latency-probe): calibration is typed, a resize
      is not a sample, and the limits read as configured` (`Refs #8 #7`).

## Task 7: A stalled target keeps its partial block; a mid-block cancel (#9)

- **Files:** `src/probe.rs`, `src/probe/error.rs`, `src/probe/fakes.rs`, `src/probe/tests.rs`,
  `src/measure/block.rs`, create `src/measure/block/stop_tests.rs` (`#[cfg(test)] mod stop_tests;`, because
  `block/tests.rs` is near 400 lines).
- **Interfaces:**
  - `ProbeError::TargetUnresponsive { timeouts: usize, samples: Vec<TimedSample> }`. The message adds "after {n}
    samples". `sample_timed` pushes each sample *before* the limit check, so the last timeout is included.
  - `FakeScreen.dead_after: Option<usize>`: taps at that index and later show nothing.
  - In `block.rs`, on `TargetUnresponsive`: `record_samples` gets the samples' anchors, and `Progress::Sampled` gets
    their latencies. Then the error returns as `MeasureError::Probe`. Evictions are not reported.
- **Tests (`stop_tests.rs`; state from `Rig::new()`, `rig.target("t", ms(5))`, `options(20)`):**
  - `an_unresponsive_target_keeps_its_partial_block`. `dead_after: Some(10)`: 6 calibration taps, 4 answered
    samples, 5 timeouts.
    - `run` returns `Probe { TargetUnresponsive { timeouts: 5, samples } }` with 9 samples, 4 `Some` and 5 `None`.
    - `recorded` holds one block of 9; a `Sampled` progress had 9; 15 keys were typed; the log ends `drop t`.
    - Break: `block.rs` maps the error without recording.
  - `a_cancel_mid_block_stops_typing_and_the_target`: `cancel_at_tap: Some((8, flag))`, with the flag in
    `options.probe.cancel`. Expect `Err(Cancelled)`, 9 keys, the log `["launch t", "drop t"]`, and nothing
    recorded. Break: Task 6's.
  - `probe/tests.rs`: the existing matches on `TargetUnresponsive(5)`/`(3)` become struct patterns.
    `consecutive_timeouts_at_limit_stop_sampling` also asserts `samples.len()`.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit `fix(jetty-latency-probe): a stalled target's samples reach
      its trace` (`Refs #9`).

## Task 8: Capture: one copy per frame, a bad format fails at once (#7)

- **Files:** `src/frame.rs` (`pub data: Arc<[u8]>`), `src/frame/tests.rs`, `src/capture/queue.rs`,
  `src/capture/stream.rs`, `src/capture/stream/tests.rs`, `src/capture.rs` (module doc), `src/probe/error.rs`,
  `src/probe/fakes.rs`, `tests/live.rs` if it no longer compiles.
- **Interfaces:**
  - The producer builds `Arc::from(bytes)`, the one copy. `FrameQueue::remember` stores a clone that shares the
    pixels. `current()` remembers only the newest frame it drains. The fakes and tests mutate through
    `Arc::make_mut`.
  - `SourceError::BadFormat(&'static str)`: `"PipeWire negotiated an unusable video format: {0}"`.
    `on_param_changed` fails with `"it could not be parsed"` or `"its size is zero"` in place of today's silent
    `return`.
  - `capture.rs`'s module doc names the remaining limits:
    - a pixel-format change mid-run reads as one change;
    - PTS is still a follow-up (#7).
- **Tests:**
  - `queue.rs`: `an_idle_current_shares_the_last_frames_pixels`. Send one frame; `next_frame` gives `f`;
    `current(NO_WAIT)` gives `g`; `Arc::ptr_eq(&f.data, &g.data)`. Break: `remember` makes a deep copy.
  - `stream/tests.rs`:
    - State: a `State` built from `queue::channel()` and a `bounded(1)` ready channel, and a `Format` pod made the
      way `enum_format_pod` makes its pod.
    - `a_zero_size_format_fails_at_once`: BGRx at 0×0 → `ready` gets `Err(BadFormat(..))`, and the queue's
      `next_frame` returns the error.
    - `an_unparsable_format_fails_at_once`: the pod without `VideoSize`. If libspa parses it anyway, record a ruling
      and drop this case.
    - Adversarial: BGRx at 1920×1080 → `Ok(Negotiated { size: (1920, 1080), .. })`.
    - Break: restore the silent `return`.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit `perf(jetty-latency-probe): a captured frame is copied once;
      a bad format fails at once` (`Refs #7`).

## Task 9: The gate counts dropped frames and chooses the refresh rate (#7, #10)

- **Files:** `src/gate.rs`, `src/gate/tests.rs`, `src/measure.rs` (`compare` passes the evictions),
  `src/measure/tests.rs`, `src/lib.rs`, `tests/live.rs`.
- **Interfaces:**
  - `#[derive(Clone, Copy, Debug)] pub struct Measured<'a> { pub samples: &'a [Option<Duration>], pub evicted: u64 }`.
  - `evaluate(a: Measured<'_>, b: Measured<'_>, refresh_hz: f64) -> Gate` and
    `check_target(side: Side, m: Measured<'_>, refresh_hz: f64)`.
  - `pub const MAX_EVICTED_PERCENT: u64 = 5`.
  - `GateFailure::FramesDropped { side, evicted: u64, total: usize }` when `evicted × 100 > total × 5`, computed in
    `u128`. Its message: "{side}: the capture dropped {evicted} frames while sampling {total} keys (more than 5%); each
    can delay a sample by a frame".
  - `Implausible`'s message reads "p50 of the successful samples …".
  - `pub struct RefreshRate { pub hz: f64, pub negotiated: bool }`;
    `pub fn refresh_rate(flag: Option<f64>, negotiated: Option<f64>) -> Option<RefreshRate>`: the flag if given;
    else a finite, positive negotiated rate; else `None`.
- **Tests (`gate/tests.rs`, with the `plausible(n, offset)` helper):**
  - `dropped_frames_up_to_five_percent_pass`:
    - 200 samples per side; 10 evicted → no failure;
    - 11 on A → `FramesDropped { A, 11, 200 }`; likewise on B;
    - `u64::MAX` → fails without overflow.
  - `every_failure_explains_itself` gains the `FramesDropped` text and the new `Implausible` text.
  - `the_flag_wins_else_the_negotiated_rate`:
    - `(Some(60.0), Some(120.0))` → 60, not negotiated;
    - `(None, Some(120.0))` → 120, negotiated;
    - `(None, None)`, `(None, Some(f64::NAN))` and `(None, Some(0.0))` → `None`.
  - `measure/tests.rs`: `compare_gate_fails_when_a_side_drops_frames`, with the `EvictingSource` setup of
    `only_evictions_while_sampling_are_reported` → `FramesDropped` for that side.
  - Break: remove the eviction check.
- `tests/live.rs`: `check_target` takes `Measured`. Its `refresh_hz()` uses `refresh_rate(REFRESH_HZ, the capture's
  rate)`.
- [ ] Red, implement, break, `scripts/check.sh`. Commit `feat(jetty-latency-probe): the gate fails a side whose
      capture dropped frames` (`Refs #7 #10`).

## Task 10: The CLI fails early and never panics on output (#9, #10)

- **Files:**
  - `src/linux.rs`, `src/linux/print.rs`; `src/target.rs`, `src/target/error.rs`, `src/target/tests.rs`;
  - create `tests/cli.rs`;
  - `scripts/perf-latency.sh`; create `scripts/tests/perf-latency.test.sh`;
  - `docs/adr/0013-wayland-latency-probe.md`.
- **Interfaces:**
  - `say!`/`say_err!` (`print.rs`): `writeln!` to the locked stdout or stderr, the result dropped. After this task,
    `grep -n 'println!\|eprintln!' src/linux.rs src/linux/print.rs` prints nothing.
  - `Target::parse(spec, root) -> Result<Target, TargetError>`. A preset name gives the preset; `cmd:<command>` with
    a non-empty command gives `Command(command)`; anything else gives `TargetError::UnknownTarget { spec }`:
    "unknown target `{spec}`: give a preset (alacritty, spike, jetty) or a command as `cmd:<command>`".
  - `--refresh-hz: Option<f64>`. `compare` takes `gate::refresh_rate(..)`; `None` →
    "the compositor reported no frame rate; pass --refresh-hz". It prints which rate the gate used. The mismatch
    warning stays when the flag is given.
  - `run --csv`: `tempfile::NamedTempFile::new_in(<parent, or ".">)` before `Devices::open`, with the error context
    `creating <path>`. It is written, then `persist`ed to the path. On any error or cancel the temp file drops.
- **Tests:**
  - `target/tests.rs`: `parse_takes_presets_and_prefixed_commands` replaces `parse_falls_back_to_command`.
    - `cmd:foot -o x=y` → `Command("foot -o x=y")`; `cmd:alacritty` → a command, not the preset.
    - `alacrity`, `Spike`, `cmd:` and `""` → `UnknownTarget`.
  - `tests/cli.rs`: each runs `env!("CARGO_BIN_EXE_latency-probe")` with the safety env (Global Constraints) and
    stdin null.
    - `a_mistyped_target_is_refused_before_the_screencast`: `compare alacrity cmd:true` → code 2; stderr names
      "unknown target `alacrity`" and not "screencast". Break: the old fallback to a command.
    - `a_closed_stdout_is_not_a_panic`: the same arguments, with stdout the writer of a `std::io::pipe()` whose
      reader was dropped first → code 2, not 101; no "panicked" on stderr. Break: print `SCOPE` with `println!`.
    - `a_bad_csv_path_fails_before_the_screencast`: `run --cmd true --csv <tmp>/missing/x.csv` → code 2; stderr has
      "creating" and not "screencast". Break: create the file after the run.
    - `a_failed_run_leaves_an_existing_csv_alone`: `<tmp>/x.csv` holds `old`; `run --cmd true --csv <tmp>/x.csv` →
      code 2 (the dead bus stops the screencast); the file still reads `old`, and `<tmp>` holds only `x.csv`.
      Break: `File::create` up front.
  - `scripts/tests/perf-latency.test.sh`:
    - Use the temp-repo setup of `bench-idle-mem.test.sh` (a copied `scripts/`, `BENCH_TOOLS` with an empty
      `alacritty`), a stub `cargo` first on `PATH`, and a stub `target/release/latency-probe` that logs its
      arguments. `LATENCY_TARGET='cmd:foot -e cat'`.
    - `t_refresh_hz_is_passed_only_when_set`: `REFRESH_HZ=120` → `--refresh-hz 120`; unset → no `--refresh-hz`.
    - `t_a_command_target_reaches_the_probe_as_one_word`.
    - Break: restore `"${REFRESH_HZ:-60}"`.
- [ ] Red, implement, breaks. Update `perf-latency.sh`'s header (`REFRESH_HZ` optional: unset, the negotiated rate;
      `LATENCY_TARGET` takes `cmd:<command>`) and `AFTER_HELP`. Run `bash scripts/tests/run-all.sh` and
      `scripts/check.sh`. Commit `fix(jetty-latency-probe): the CLI refuses typos and bad paths before the dialog,
      and survives a lost terminal` (`Refs #9 #10`) and `test(scripts): perf-latency passes the refresh rate only
      when set` (`Refs #10`).
- [ ] Revise ADR-0013 per `docs/rules/process/docs-and-rules.md`. Edit the "Gate" bullet (dropped frames) and the
      Consequences line "The refresh rate is given by hand (default 60 Hz …)". Add `; revised 2026-12-14 (#7, #10)`
      to the status line and a `## Revisions` entry that quotes both old sentences. Commit
      `docs(adr): the latency gate counts dropped frames and reads the refresh rate` (`Refs #7 #10`).

## Task 11: Token folder, error hints, stats (#11)

- **Files:** `src/token.rs`, `src/capture.rs` (a test module), `src/probe/error.rs` (a test module), `src/stats.rs`.
- **Requirement:**
  - `save_token_at` creates its folder with `jetty_platform::create_private_dir_all`, which tightens an existing
    folder to 0700 and checks its owner (`unix/files.rs:219-266`).
  - `stats.rs:63` becomes `#[expect(clippy::cast_precision_loss, reason = "...")]`.
- **Tests:**
  - `an_existing_wide_folder_is_tightened`: `<tmp>/latency-probe` made 0755; after `save_token_at`, the folder is
    0700 and the file 0600. Break: `DirBuilder` again.
  - `portal_errors_map_to_their_hints`:
    - `Response(Cancelled)` → `PortalDenied`;
    - `Response(Other)` → `PortalRefused`;
    - `PortalNotFound(OwnedInterfaceName::try_from("org.freedesktop.portal.ScreenCast"))` → `PortalMissing`, its
      message naming xdg-desktop-portal;
    - `NoResponse` → `Portal`;
    - each message starts with the context.
  - `uinput_failures_carry_a_hint`: `PermissionDenied` → "setfacl"; `NotFound` → "modprobe uinput"; `TimedOut` → the
    context alone.
  - `one_sample_is_every_statistic`: n 1; min, p50, p95, max and mean all 7 ms; sd 0.
  - Breaks: swap two arms in `portal_error` and in `uinput_hint`.
- [ ] If `command -v shellcheck` succeeds, run it on `scripts/perf-latency.sh` and the new suite, and fix what it
      finds. Otherwise record NOT MEASURED; the item stays on #11.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit `fix(jetty-latency-probe): the token folder is tightened;
      the error hints and stats are pinned` (`Refs #11`).

## Task 12: Close the plan

- [ ] **Follow-ups.** Do the follow-ups this work turns up, before landing: items of #7–#11, work in the files above,
      and what the reviews found there. Each must need no owner ruling and take about half a day or less. Land
      them with this work. File each deferred item as an issue with a recommendation. #7's PTS and the
      non-KWin `maxFramerate` check need a display: they stay on #7.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --
      tools/jetty-latency-probe crates/jetty-platform scripts/perf-latency.sh docs/adr/0013-wayland-latency-probe.md`.
      Re-read each change against this plan; `jetty-platform/src/lib.rs` is where x11-hardening, context-mount and
      the links plans also add lines. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, with every count and the untouched check.
- [ ] Write "## Ledger of rulings" here (base sha, Task 0's counts and answers, each ruling). Commit
      `docs(plans): the probe round 2 plan's ledger of rulings`.
- [ ] **Land:** `scripts/land.sh`, which prints `land: LANDED <sha> on main`.
- [ ] **Issues:**
      - `gh issue close N --comment "Landed in <sha>: <one line>"` for #8, #9 and #10. #9's comment cites the
        spike measurement.
      - #11 too, unless shellcheck did not run; then comment on what landed, leaving that item.
      - #7: a comment naming what landed and what is left (PTS, other compositors).
      - #482: a comment saying that its one live run now also covers this plan.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`, in this session.
- [ ] **Clean up:** remove the worktree and the `plan/probe-round2` branch.
- [ ] **Report:** the ledger, the counts, and the owner's check, marked NOT MEASURED:
      `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture`, then
      `LATENCY_TARGET=jetty scripts/perf-latency.sh` (#482). It covers Review Focus 1, 2 and 4, `EchoOff` on a real
      terminal, and the negotiated refresh rate.

## Ledger of rulings

Executed 2026-12-15 from 332015a2, rebased onto 1a9f5501 without conflicts.

**Pre-flight.** Gate at 332015a2: cargo Passed: 6613, Failed: 0, Ignored: 40. `jetty-latency-probe` lib Passed: 151,
Failed: 0; `jetty-platform --lib unix::` Passed: 133, Failed: 0. Every file, line and API the plan cites was found. No
commit since f40bc55b touched the probe. The spike server exited 0 at once when its shell exited. `shellcheck` is not
installed.

**Rulings** (what, why, cost if wrong):

1. Task 8 edits every test and fake that builds a `Frame`, beyond its file list: the `Arc` needs it. Cost: none.
2. The full gate runs at every task's end: it takes about 5 minutes here. Cost: none.
3. `scripts/release-gate.sh` joins the allowed files: one line classifies the test variable
   `JETTY_PLATFORM_PARENT_DEATH_CHILD`, which `repo.test.sh` requires. Cost: one line.
4. A new test, `two_changes_in_one_row_give_the_whole_span`, pins `diff_bbox`'s `rev()`. The test the plan named has one
   change per row and passes without it. Cost: one extra test.
5. `region_too_large_names_the_configured_limit` uses a 26×20 region: the plan's state is exactly 10%, which is not
   above a 0.10 limit. Cost: none.
6. `probe/tests.rs` (673 lines) is split by subject, and the CSV code of `linux.rs` moves to `linux/csv.rs`. Cost: none.
7. A pod that `parse_format` or `info.parse` refuses is `BadFormat`; a media type other than raw video stays ignored,
   because the stream offers only raw video. Cost: one arm.
8. The `info.parse` arm stays untested: libspa accepted every wrongly typed property tried. Cost: one untested guard.
9. `--refresh-hz` refuses NaN, infinities and values of 0 or less. Cost: one parser.
10. The CSV path is only checked before the dialog; its temp file is created after `Devices::open`. The plan's order left
    a stray file when a signal came during the dialog (reproduced). A directory or a trailing slash is refused too.
    Cost: one extra create.
11. A saved CSV keeps the umask's permissions, not `NamedTempFile`'s 0600. Cost: one builder call.
12. Left as they are: the two explicit drops of `EchoOff`, `Progress::Calibrated` carrying a `Region`, `--csv` to a
    device failing early, a symlinked CSV being replaced, `probe.rs` at about 490 lines. Cost: cosmetic.
13. **The dropped-frame gate counts only evictions between a key and the end of the wait for its change.** The plan's
    count included the random gap between keys, where the probe reads no frames and drops delay nothing: a valid run
    with two short animations on screen failed (reproduced). The 5% limit is unchanged. Cost: the gate is more lenient
    about drops between keys; one counting point to move.
14. **A probe in the background of its terminal leaves echo alone and warns.** Changing the terminal there stops the
    process with `SIGTTOU` (reproduced). Refusing to run was the alternative; it would end backgrounded runs that worked
    before, and this plan says a failed echo change only warns. Cost: such a run can still calibrate on an echoing
    terminal; the warning says so.
15. The 1000 Hz `maxFramerate` ceiling could be negotiated back by a compositor that does not limit it. It is left to #7's
    non-KWin check: the gate would be too strict, never too lenient. Cost: a false failure there.

**Reviews.** Every task had its own review; Tasks 2, 8 and 10 needed one fix round each. The whole-branch review found 2
Important and 6 Minor items; one fix wave closed all but ruling 15, and its re-review was clean.

**Final counts** at 48f966e3: cargo Passed: 6840, Failed: 0, Ignored: 41; script suites Passed: 301, Failed: 0.

**NOT MEASURED** (the owner's live run, #482): `EchoOff` on a real terminal, the background warning, the negotiated rate,
the dropped-frame count on a real capture, `SIGHUP` and `SIGKILL` mid-run, and saving a CSV after a real run. `shellcheck`
on `scripts/perf-latency.sh` stays on #11.
