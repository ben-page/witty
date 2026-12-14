# Bench Tooling Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The release gate and the overnight run survive TERM and HUP, record what the measured binaries read, and
count the tray. The bench scripts' known holes are closed, and the overnight run takes the review's quiet-machine
baselines. This plan lands before the owner's overnight perf run (#404).

**Architecture:** Bash under `scripts/` with stub-based suites in `scripts/tests/` (run by `run-all.sh`, one suite
per `*.test.sh`). Two Rust bench files change: `crates/jetty-term/benches/pipeline.rs` and
`crates/jetty-render/benches/prepare.rs`. Two suites that pass 400 lines are split before they grow. One sentence of
the product spec's §6 changes.

**Tech Stack:** bash 5, python3 (`-I`; stubs and TOML parsing in tests), git, criterion. `dbus-daemon` at run time only
(the gate's suites use a stub). No new dependency.

**Spec:** the issues.
- #79: release-gate.sh traps only INT. On TERM or HUP the summary is lost, and the inhibitor may outlive the run.
  Trap both like INT, with a test per signal.
- #273: record the variables the measured binaries read (`JETTY_LOG`, …) in `env.txt` and on the summary's first
  line, as the knobs are. A repo test keeps the list in step with the sources.
- #78: test gaps.
  - bench-ab: the temp dir's removal, a failing HEAD build, a failing `bench-headless.sh`, the `ROUNDS` override, and
    the cleanup fallback.
  - release-gate: the `.2` suffix by name; `wait_for_load`'s poll, timeout and Ctrl-C; the partial `slice.txt` after
    SIGINT; the 100-try run-folder bound; the `systemd-inhibit` fallback; the no-inhibitor warning.
- #275: a second INT/TERM during `cleanup_common` aborts it. Ignore signals there, and test it with the real-signal
  launcher.
- #272: the vtebench pin accepts a checkout with local edits. Accept bench-setup's one `[workspace]` append and
  nothing else.
- #274: install-desktop.sh must write `%` in `Exec` as `%%`.
- #139, three items:
  - `thread_snap` prints a junk line for an exited process, and a `|` in a thread's comm breaks it;
  - `cd '$ROOT'` breaks on a quote in the path;
  - `search_10k_x_200` must assert that its pattern is absent.
- #528: perf-overnight.sh gains these steps, and `--dry-run`, the header and `perf-overnight.test.sh` cover each:
  - A/As (`BENCH=<t> ROUNDS=5 bench-ab.sh HEAD`) for `jetty-agents/replay`, `jetty-platform/proc_cwd` and
    `jetty-tray/update`;
  - `PREVIEW=1` beside `PREVIEW=0` in `bench-headless.sh`;
  - `--thread-stats` with `--preview`;
  - `flood_echo` (`--ignored --nocapture`).
- #420: the idle gate runs the tray under a private session bus. `TRAY_RUNS=1` becomes the default, and the gate line
  reads `server + client + tray`. The spec §6 sentence goes in the same commit, with release-gate's threshold text and
  its test.
- #398: a bench id that times a glyph-atlas miss (a cleared atlas redrawing 200×50).
- #267 (part): the refusal cases in release-gate.test.sh get a lighter setup. The rest of #267 (`run-all.sh`) is the
  gate-health plan's.

**Binding:** `docs/engineering/standards.md` §2 (no `unwrap` outside tests), §3 (testing; real-daemon tests stay
out of the gate), §6 (who measures what: a session opens no window; a noisy run is NOT MEASURED).

**Out of scope:** the ligature bench ids (#416/#159) wait on the owner's decision about a ligature font. The rest of
#139: latency-split's even-count fixture, and the shared logging helper (#494).

**Already done (close or trim at landing):**
- #139, `hooks.sock` in drainbench: obsolete. `grep -rn hooks.sock tools/jetty-drainbench/src` finds nothing.
- #139, the `next_trace_log` test: done. `next_trace_logs` is tested in
  `tools/jetty-latency-probe/src/target/jetty/tests.rs:74–90`.
- #139, mawk e-notation: partly done. The hops print through `%.0f` (`latency-split.sh:128–130`), but the stage
  deltas still go through `print` (:199–201). Above 2^31 ns, a stage over 2 s, they keep only 6 significant digits.
  This plan does not change it; the #139 comment says so.
- #78, "remove fails → prune": prune is gone. `remove_src` (bench-ab.sh:76–80) falls back to `rm -rf`, and Task 10
  tests that fallback. bench-ab's worktree cleanup after success and after a failed base build is already tested
  (`t_ab_cleans_up_after_success`, `_after_failed_build`).
- #79, "the inhibitor may outlive it": not reproduced. Bash runs the EXIT trap, `stop_inhibitor`, on an untrapped
  TERM or HUP (decision 1). Task 2's tests pin it anyway.

**Flag for the owner:** decision 1 (TERM sent to the script's pid alone stops the run only after the running gate
exits). Task 9 edits the product spec, which the unlanded `plan/tab-bar-feedback` also edits, in other hunks
(`git diff main...plan/tab-bar-feedback -- docs/superpowers/specs/` touches §7 and the chrome bullets, not §6 lines
152–154).

## Owner decisions taken by this plan

| # | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1 | TERM or HUP kills release-gate at once. Bash still runs the EXIT trap, so the inhibitor stops (checked: `trap … EXIT; sleep 30` under `kill -TERM` runs the trap at once, exit 143). The running gate is orphaned and no summary is written. | Trap TERM (143) and HUP (129) as INT is trapped. A signal to the process group (a terminal hangup, Ctrl-C, `kill -- -PGID`) stops the run at once. A signal to the script's pid alone stops it after the running gate exits, because bash runs a trap only after the foreground command ends. The header says so. | Forwarding the signal would need each gate run as a background job. Background jobs of a non-interactive shell start with SIGINT ignored, which silently disables every gate script's own INT trap. |
| 2 | The `tee` that keeps each gate's output ignores INT only (release-gate.sh:235–237, 259; perf-overnight.sh:197, 287). | It ignores INT, TERM and HUP. `summary.txt` is written before it is printed. | A group signal kills `tee`. The dying gate's cleanup output then raises SIGPIPE mid-cleanup, and printing to a hung-up terminal loses the summary. |
| 3 | perf-overnight.sh has the same INT-only trap (:125–126). | The same fix there. Its release-gate step's 129 and 143 also stop the run. | The overnight run (#404) keeps #79's fault. |
| 4 | `bench_traps` traps INT and TERM; `cleanup_common` can be cut short by any signal. | `cleanup_common` starts with `trap '' INT TERM HUP`. `bench_traps` stays as it is: an untrapped HUP already runs the EXIT trap, as decision 1 found. | Without HUP in the ignore list, a hangup that arrives during a gate's cleanup leaves its temp dir behind. |
| 5 | Nothing records the binaries' variables. | Explicit lists in release-gate's classification block: `BINARY_ENV` (recorded when set) and `BINARY_ENV_UNRECORDED` (`NAME\|reason`). A scanner in `repo.test.sh` fails on a direct read in neither list. The first line always says `binary env: none` or the names. | A `JETTY_*` prefix rule would record `JETTY_TERMINAL_ID` and the other shell-integration variables on every run started from a Jetty terminal. |
| 6 | `TRAY_RUNS=0`. The tray would join the owner's session bus. | With `TRAY_RUNS=1` (the default), `private_bus_start` runs a `dbus-daemon` on `$JROOT/run/bench-bus` with a minimal config: no `<servicedir>`, so nothing is activated on it. The address goes into `JENV`, so both the server and the client get it; the tray takes the client's address (`apps/server/src/tray_helper.rs:26`). The daemon carries `BENCH_TAG`, so `kill_own` stops it on every exit. A missing daemon exits 2 (unfit). | `dbus-run-session` re-execs the script. Its daemon is not tagged, and a Ctrl-C kills `dbus-run-session` before it reaps the daemon. Either way, the client's desktop-font query (`jetty-platform/src/desktop.rs`) finds no portal on the private bus and uses fontconfig's monospace. |
| 7 | With `TRAY_RUNS=1`, a tray that never starts still yields a gate over server + client. | The gate FAILs, with no valid measurement. | A PASS that leaves out the tray. |
| 8 | — | Tests use a stub `dbus-daemon` (seam `BENCH_DBUS_DAEMON`, classified as a seam). Task 9 checks the real daemon once by hand, headless. | A real daemon in the gate breaks standards §3's rule that real-daemon tests are ignored. |
| 9 | `%` is passed through. | Escape it as `%%`. That is the spec's escape, and the path stays installable. | Refusing it fails an install whose path is valid. |
| 10 | The pin compares HEAD only. | Accept a clean checkout, or one whose only change is ` M Cargo.toml`, equal to `git show HEAD:Cargo.toml` plus `\n[workspace]\n`. bench-setup re-fetches an edited checkout (`rm -rf`, as for a wrong commit). | A diff-based rule depends on the diff options. Leaving the checkout as it is keeps bench-setup exiting 1 with no fix. |
| 11 | `tid\|comm\|cpu\|vol`. | `tid\|cpu\|vol\|comm`, with comm last. The reader rejoins fields 4..NF, and a newline in a comm becomes a space. | Sanitising `\|` alters the name shown. |
| 12 | — | `prepare/atlas_miss_200x50` clears the atlas untimed (`res.shared.set_font(&FontSettings::default(), 1.0)` clears it: `atlas.rs:233`) and is read beside `prepare/full_200x50`. | The old cached path is gone, and `bench-ab.sh` refuses an id that A does not list, so the "old path" comparison in #398 cannot be run. |
| 13 | — | The new overnight steps sit beside the step they pair with: `bench-headless-preview` after `bench-headless`, `thread-stats-preview` after `thread-stats`, then `ab-replay`, `ab-proc-cwd`, `ab-tray-update` and `flood-echo` (3 runs) after `ab-switch`. | Another order changes no number. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh bench-tooling` (`~/Solutions/jetty-bench-tooling`, branch
  `plan/bench-tooling`). Never commit on `main`.
- TDD. `scripts/check.sh` is green before every commit; report its counts ("Passed: N, Failed: 0" from `run-all.sh`,
  plus the `cargo test` totals). Show every new test failing once against the break its step names, then revert.
- Conventional Commits: scope `scripts`, or the crate for the benches (`test(jetty-term): …`). Stage by path. Each
  commit carries `Refs #N` for its issue(s).
- No sleep as synchronisation in a new test. A test waits on a fifo read with `read -t` (the pattern of `start_tagged`
  in `bench-common.test.sh`), a pidfile, or a process's exit. Stubs may block on a fifo. The gate-health plan makes
  `run-all.sh` start every suite at once, so a bound in a new test is a liveness limit (60 s), never a timing.
- No window opens in any test or check this session runs (standards §6). `bench-idle-mem.sh`, `bench-slice.sh`,
  `perf-latency.sh` and `release-gate.sh` run for real only on the owner's machine.
- **Untouched:** this prints nothing at every task:
  `git diff main...HEAD -- scripts/check.sh scripts/land.sh scripts/tests/run-all.sh scripts/tests/run-all.test.sh scripts/tests/land.test.sh scripts/tests/check.test.sh crates/jetty-config crates/jetty-core crates/jetty-vt crates/jetty-term/src crates/jetty-server crates/jetty-context crates/jetty-ui crates/jetty-platform crates/jetty-render/src crates/jetty-tray crates/jetty-dbus apps tools docs/adr docs/user docs/engineering docs/rules CLAUDE.md`.
  The spec is edited in Task 9 only.
- Keep a ledger of rulings (deviation, reason, cost if wrong). Write it into this file at the end, as "## Ledger of
  rulings".

## Review Focus

1. **Closing the terminal mid-run** (HUP to the group): the gate's cleanup finishes, `summary.txt` exists, and the
   inhibitor is gone. Tested in Task 2 (HUP to the group) and Task 6 (a hangup during cleanup).
2. **A second Ctrl-C while a gate cleans up** leaves no temp dir. Tested in Task 6.
3. **A gate started from inside a Jetty terminal** records none of Jetty's own handoff variables. Tested in Task 5
   (`JETTY_TERMINAL_ID` set).
4. **The tray run on the owner's desktop** shows no second icon in the real tray. Task 9 tests that the address
   overrides the caller's. The windowed run is the owner's (#404): NOT MEASURED here.
5. **A checkout path holding `'`, `"`, `\`, `$(…)` or `%`.** Tested in Tasks 8 and 11.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh` and stop unless it is green. Record its counts, and `time bash
      scripts/tests/release-gate.test.sh` (41 passed, 13.0 s at aba7ddb1 with load 2.4), in the ledger.
- [ ] `git log --oneline aba7ddb1..main -- scripts crates/jetty-term/benches crates/jetty-render/benches
      docs/superpowers/specs`. Re-read each change against the tasks, and rule on any conflict.
- [ ] Re-locate the cited lines, and fix any citation that has moved:
  - `grep -n "trap\|tee\|threshold()\|until mkdir\|wait_for_load()" scripts/release-gate.sh scripts/perf-overnight.sh`;
  - `grep -n "bench_traps()\|cleanup_common()\|jetty_config()\|vtebench)" scripts/bench-common.sh`;
  - `grep -n "TRAY_RUNS\|IN_ROOT=\|thread_snap()" scripts/bench-idle-mem.sh`;
  - `grep -n "tray helper is not yet" docs/superpowers/specs/2026-12-04-agent-terminal-design.md`.
- [ ] `wc -l scripts/tests/*.test.sh`. Today `release-gate.test.sh` is 493 lines and `bench-ab.test.sh` 393. If
      either is now split, rule on it.

## Task 1: release-gate.test.sh splits, and its refusal cases share one repo (#267, part)

- **Files:** Create `scripts/tests/release-gate.fixture.sh` (sourced, not a suite) and
  `scripts/tests/release-gate-inputs.test.sh`. Modify `scripts/tests/release-gate.test.sh`.
- **Interfaces (fixture):** today's lines 8–162 move: TMP and its trap, `ok`, `bad`, `inside`, the stubs,
  `pinned_tools`, `setup`, `gate`, `order`, `row`, plus `refused` and `gone`. `setup NAME` becomes
  `new_repo` (git init, copy scripts, commit) + `stage NAME` (`$T`, logs, `pinned_tools`, env).
  `setup_refusal NAME` builds one repo for the suite on its first call, and later calls reuse it: each deletes
  `$R/target` (checked with `inside`) and calls `stage NAME`.
- **Requirement:** the split is a move, and the tests keep their names and assertions.
  - `release-gate.test.sh` keeps the run outcomes, the D-Bus rows, the SIGINT test, the inhibitor tests and the
    summary tests.
  - `release-gate-inputs.test.sh` takes the rest: the refusals, the pins, `env.txt`, the knobs, the seams, the
    test-run label, the build command and the latency tests.
  - Every case that asserts `refused`, and the refused half of `t_inhibitor_not_started_when_refused_or_none`,
    calls `setup_refusal`, except `t_refuses_dirty_tree`, which dirties its repo.
- [ ] Move. The totals of the two suites equal Task 0's 41, each name once (`grep -ho '^t_[a-z0-9_]*' … | sort | uniq
      -d` prints nothing). Show the reuse guard working: drop `setup_refusal`'s delete and plant `$R/target/gate`
      before one refusal case; that case fails `refused`. Revert.
- [ ] Record `time` for both suites against Task 0's number. `scripts/check.sh`. Commit
      `test(scripts): release-gate's suite splits in two, and its refusal cases share one repo` (`Refs #267`).

## Task 2: release-gate stops cleanly on TERM and HUP (#79, the medium bug)

- **Files:** Modify `scripts/release-gate.sh`, `scripts/tests/release-gate.fixture.sh`,
  `scripts/tests/release-gate.test.sh`.
- **Requirement:**
  - The traps are `INT→INTERRUPTED=130`, `TERM→143` and `HUP→129`. Every `STOP=130` on interruption becomes
    `STOP=$INTERRUPTED`, and a build cut short exits with it.
  - `run_gate`'s stop codes are `2|129|130|143`. Every gate's and the D-Bus suite's `tee` runs under
    `trap '' INT TERM HUP`.
  - `summary > "$RUN/summary.txt"; cat "$RUN/summary.txt"`.
  - The header's Exit and abort lines name 129 and 143, and decision 1's rule on the script's pid alone.
- **Fixture:**
  - `launch_gate`: today's python launcher (`t_sigint_stops_and_keeps_partial_results`) as a function. It sets
    `GATE_PID`; `finish_gate` waits for it and sets `rc`, `OUT_TXT` and `RUN`.
  - The slice stub writes a line to the fifo `$SLICE_READY` instead of touching a file.
  - New `SLICE_HOLD`: the stub prints its full PASS output, then blocks on reading that fifo.
- **Tests (`release-gate.test.sh`):**
  - `t_sigint_…` asserts that the partial `$RUN/slice.txt` holds the `scrolling` line (#78).
  - `t_hup_to_the_group_stops_and_keeps_partial_results` and `t_term_to_the_group_…`: the SIGINT test's state, with
    `RELEASE_GATE_INHIBIT="bash $STUBS/inhibit.sh"`, and `kill -HUP` / `-TERM -- -$GATE_PID` once slice is ready.
    - rc is 129 / 143, and order is `idle slice`.
    - slice row: `NOT RUN stopped: exit 129 (` / `143 (`.
    - latency is NOT RUN, and `summary.txt` equals the printed summary.
    - `gone "$INHIBIT_PID_FILE"` and `gone "$INHIBIT_PID_FILE.child"`.
  - `t_term_to_the_script_alone_stops_after_the_running_gate`: `SLICE_HOLD`; `kill -TERM $GATE_PID` (not the group);
    then release the stub through the fifo.
    - rc is 143, and the slice row is `slice PASS`.
    - latency is NOT RUN, and the D-Bus log is empty.
  - `t_hung_up_gate_stops_the_run`: `IDLE_RC=129` gives rc 129, and slice NOT RUN (the twin of
    `t_terminated_gate_stops_the_run`).
- [ ] Write the tests. Each new one fails at HEAD: the run dies with no summary, the inhibitor log is not `gone`, or
      rc is 1. Implement. Show the HUP test failing once with the HUP trap removed, and the group tests failing with
      `tee`'s `trap ''` back to `INT` only. Revert.
- [ ] `scripts/check.sh`. Commit `fix(scripts): the release gate stops cleanly on TERM and HUP` (`Refs #79 #78`).

## Task 3: the overnight run stops cleanly on TERM and HUP (#79, same fault)

- **Files:** Modify `scripts/perf-overnight.sh`, `scripts/tests/perf-overnight.test.sh`.
- **Requirement:**
  - Task 2's trap rule, the `tee` rule (at :197 and :287), and summary-then-print, in perf-overnight.sh.
  - A step that exits 129, 130 or 143, or a trapped signal, sets `STOP` to that code and NOTE `stopped: exit N`.
  - Header: the Exit line adds 129 and 143.
- **Tests:** the stub gains `HOLD_STEP=<name>`: that step writes to the fifo `$HOLD_READY`, then blocks reading
  `$HOLD_GO`. Launch through the python launcher, in the same way as Task 2's `launch_gate`.
  - `t_hup_stops_the_run_and_keeps_the_summary`: `HOLD_STEP=criterion`,
    `PERF_OVERNIGHT_INHIBIT="bash $STUBS/inhibit.sh"`, and HUP to the group.
    - rc is 129, and criterion reads `stopped: exit 129`.
    - engine-gate is NOT RUN, `summary.txt` exists, and the inhibitor pid is dead.
  - `t_term_stops_the_run_…`: the same with TERM: 143.
  - `t_a_terminated_release_gate_stops_the_run`: `RELEASE_GATE_RC=143` gives rc 143, and no headless step runs.
- [ ] Fail first: at HEAD the HUP case dies without `summary.txt`. Implement. `scripts/check.sh`. Commit
      `fix(scripts): the overnight run stops cleanly on TERM and HUP` (`Refs #79`).

## Task 4: release-gate's untested paths (#78)

- **Files:** Modify `scripts/tests/release-gate.test.sh`. Create `scripts/tests/inhibitor.test.sh`. Change no
  script; if a test finds a bug, fix it and add a ruling.
- **Tests (`release-gate.test.sh`):**
  - A `date` stub dir (prepended for one test only) prints a fixed stamp for `+%Y%m%dT%H%M%SZ` and a fixed date for
    the `env.txt` format.
    - `t_same_second_rerun_gets_dot_2`: two runs → the folders `<short>-<stamp>` and `<short>-<stamp>.2`.
    - `t_run_folder_bound_is_100`: pre-create the base and `.2`…`.100`; the run exits 2 with `cannot create a run
      folder`, an empty order log, and no inhibitor. Adversarial: with `.100` not pre-created, rc is 0 and the
      run's folder ends in `.100`.
  - A `sleep` stub (one test's PATH) handles `sleep 10` only and passes every other call to the real sleep.
    - `t_load_wait_polls_until_quiet`: the stub swaps in `load.ok`, so one `waiting (0 of 300 s)` line, then the
      gates run, rc 0.
    - `t_load_wait_times_out_after_its_budget`: `RELEASE_GATE_LOAD_WAIT=20`, the load stays high, and the default
      preflight is used: waiting lines `0 of 20` and `10 of 20`, then rc 2 from the preflight.
    - `t_ctrl_c_during_the_load_wait_stops_with_130`: through `launch_gate`, the stub sends `kill -INT $PPID`; rc
      is 130, the order log is empty, and every row is NOT RUN.
- **Tests (`inhibitor.test.sh`):**
  - Source `scripts/inhibitor.sh` in a subshell. PATH is a temp dir of symlinks to `bash setsid mktemp sleep touch
    sh rm kill`, plus stubs.
  - `t_systemd_inhibit_is_the_fallback`: only a `systemd-inhibit` stub, which logs its args and execs the rest. The
    args start `--what=idle:sleep --who=release-gate --why=release gate running`, and the lock is held
    (`INHIBIT_PID` alive) until `stop_inhibitor`.
  - `t_no_inhibitor_warns_and_returns`: neither stub. Exit 0, stderr names both tools, and `INHIBIT_PID` is empty.
  - `t_none_starts_nothing`.
- [ ] Each test passes at HEAD; they pin existing behaviour. Show each failing once against a named break: the bound
      raised to 101, the `INTERRUPTED` check dropped from `wait_for_load`, or the `systemd-inhibit` branch removed.
      Revert. `scripts/check.sh`. Commit `test(scripts): the release gate's folder, load-wait and inhibitor paths`
      (`Refs #78`).

## Task 5: the release gate records what the binaries read (#273)

- **Files:** Modify `scripts/release-gate.sh`, `scripts/tests/release-gate-inputs.test.sh`,
  `scripts/tests/repo.test.sh` (a new test, added at the end).
- **Interfaces:**
  - In `# classification:begin…end`:
    - `BINARY_ENV=(…)`: the names the binaries under `apps/` read that change a run. At least `JETTY_LOG`,
      `JETTY_LATENCY_TRACE`, `JETTY_TRAY`, `JETTY_TAKEOVER_FAIL`, `JETTY_TAKEOVER_PROTO`, `JETTY_TAKEOVER_HOLD`,
      `JETTY_TEST_PANIC_FILE` and `WGPU_POWER_PREF`.
    - `BINARY_ENV_UNRECORDED=('NAME|reason' …)`: the session's and the handoff names (`HOME`, `XDG_*`,
      `WAYLAND_DISPLAY`, `DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `JETTY_TERMINAL_ID`, `JETTY_HOOK_SOCKET`, …).
  - `env.txt`: `binary env: NAME=<quote value>` per set name, sorted, or `binary env: none set`. The first line
    appends `; binary env: <words>` or `; binary env: none`.
- **Scanner (`repo.test.sh`, `t_every_variable_the_binaries_read_is_listed`):** python `-I` over `apps/*/src` and
  `crates/*/src`, skipping `tests.rs` and `tests/`.
  - Captures `env::var(_os)?\(\s*"NAME"` and `env::var(_os)?\(\s*IDENT\s*\)` with `IDENT` resolved from
    `const IDENT: &str = "NAME"` in the same file. An unresolved upper-case ident fails, naming it.
  - Each name must be in exactly one list. The test's comment says what it cannot see: names passed through a
    closure (`client_env`, `from_vars`, `shells.rs`) and library reads; those are listed by hand.
- **Tests (`release-gate-inputs.test.sh`):** `stage` unsets every `BINARY_ENV` name (read from the block with
  `eval`), so a caller's `JETTY_LOG` cannot leak in.
  - `t_binary_env_is_recorded_and_named_in_the_summary`:
    - none set → `binary env: none set`, and the first line ends `; binary env: none`;
    - `JETTY_LOG='debug,jetty=trace' WGPU_POWER_PREF=high` → two lines, and the first line ends
      `; binary env: JETTY_LOG='debug,jetty=trace' WGPU_POWER_PREF=high`;
    - adversarial: `JETTY_TERMINAL_ID=7 HOME=/x` set → neither is recorded.
  - The knob test's exact first-line strings gain `; binary env: none`.
- [ ] The scanner first: run it and list its finds in the ledger, then place each. Show it failing with
      `JETTY_LOG` dropped from `BINARY_ENV`. Then the recording test: fail, implement, pass. `scripts/check.sh`. Commit
      `feat(scripts): the release gate records the variables the measured binaries read` (`Refs #273`).

## Task 6: bench cleanup survives a second signal and a hangup (#275)

- **Files:** Modify `scripts/bench-common.sh`, `scripts/tests/bench-common.test.sh`.
- **Requirement:** `cleanup_common`'s first line is `trap '' INT TERM HUP`. The header comment
  (bench-common.sh:76–79) says that cleanup ignores further signals.
- **Tests:** `write_probe` moves its marker and `PROBE_TRAP_DELAY` from the `cleanup_common` wrapper to a `kill_own`
  wrapper. `kill_own` is `cleanup_common`'s first call after the new `trap ''`, so the marker means that cleanup has
  started with signals ignored. The two existing probe tests keep passing.
  - `t_second_signal_during_cleanup_is_ignored`: `PROBE_TRAP_DELAY=2`, TERM; once the marker exists, INT, then TERM
    again. `probe_result … 143`: the temp dir is gone, and so is the sleep.
  - `t_hangup_during_cleanup_is_ignored`: the same, with HUP as the second signal.
- [ ] Both fail at HEAD: the second signal ends the shell inside its EXIT trap, so JROOT is left. Implement; both
      pass. `scripts/check.sh`. Commit
      `fix(scripts): a bench's cleanup ignores further signals and runs on a hangup` (`Refs #275`).

## Task 7: the vtebench pin refuses local edits (#272)

- **Files:** Modify `scripts/bench-common.sh`, `scripts/bench-setup.sh`, `scripts/tests/bench-common.test.sh`,
  `scripts/tests/bench-setup.test.sh`, `scripts/tests/release-gate.fixture.sh` (its stub git).
- **Interfaces:**
  - `vte_edits` prints one porcelain line per change other than decision 10's, or nothing. It runs
    `git -C "$VTE_DIR" status --porcelain=v1 --untracked-files=all` and `git -C "$VTE_DIR" show HEAD:Cargo.toml`.
  - `pin_status vtebench` adds `vtebench: $PIN_VTEBENCH has local edits: <paths>` after the commit check.
  - bench-setup re-fetches when `vte_head` is off the pin or `vte_edits` prints anything.
- **Tests:**
  - `bench-common.test.sh`, `t_vte_edits_allows_only_the_workspace_append`: a real repo with `Cargo.toml` ending in
    a newline, `.gitignore` `/target/`, and `benchmarks/cat/benchmark`, committed.
    - Nothing is printed for: clean; bench-setup's exact append; a file under `target/`.
    - A line is printed, naming the path, for:
      - the append plus one more line;
      - a deleted `Cargo.toml` line plus the append;
      - a benchmark modified;
      - an untracked `benchmarks/x`;
      - a staged change.
    - Through `pin_status vtebench`, with `PIN_VTEBENCH` set to the fixture's HEAD in the subshell, the message
      above appears.
  - `bench-setup.test.sh`: its stub git answers `status` from `<dir>/.git/status` (empty if absent) and `show`
    with the checkout's original `Cargo.toml`.
    - `t_edited_vtebench_checkout_is_replaced`: after a first run, write ` M benchmarks/cat/benchmark` into
      `.git/status`. The second run logs a fetch and exits 0.
  - The release-gate fixture's stub git answers `status` from `.git/status` (empty by default).
- [ ] The tests fail at HEAD (no `vte_edits`; the edited checkout passes the pin). Implement. `scripts/check.sh`.
      Commit `fix(scripts): the vtebench pin refuses a checkout with local edits` (`Refs #272`).

## Task 8: bench-idle-mem's thread lines and quoting (#139)

- **Files:** Modify `scripts/bench-idle-mem.sh`, `scripts/bench-common.sh`, `scripts/tests/bench-common.test.sh`.
  Create `scripts/tests/bench-idle-mem.test.sh`.
- **Interfaces:**
  - `sh_quote STR` (bench-common) prints STR as one POSIX `sh` word: single quotes, with `'` as `'\''`.
  - `jetty_config` escapes `\` and then `"` for a TOML basic string.
  - bench-idle-mem: `IN_ROOT="cd $(sh_quote "$ROOT") && "`.
  - `thread_snap` skips a missing `$t` (`[ -d "$t" ] || continue`) and writes `tid|cpu|vol|comm` (decision 11);
    `thread_report` reads that.
- **Tests:**
  - `bench-common.test.sh`, `t_jetty_config_runs_in_an_awkward_folder`: for the folders `it's`, `a"b`, `a\b`,
    `a b` and `$(touch pwned)`:
    - `jetty_config "cd $(sh_quote "$d") && pwd"` into a temp `JROOT`, then python `tomllib` parses the shell list;
    - `sh -c` of its third item prints `$d`;
    - no `pwned` file exists.
  - `bench-idle-mem.test.sh` loads `thread_snap` and `thread_report` with `eval "$(sed -n '/^thread_snap() {/,/^}/p' …)"`,
    as release-gate's suite loads `make_data`.
    - `t_thread_snap_of_a_gone_process_prints_nothing`: the pid of a reaped `true`.
    - `t_thread_report_keeps_a_comm_holding_a_bar`: a background bash writes `a|b` to `/proc/$BASHPID/comm`, then
      blocks on a fifo. Take two snapshots into `$SNAP`. The report line holds `a|b[<tid>]` and `cpu <n> ms`.
- [ ] All three fail at HEAD (junk line; `a[`; a TOML or `cd` error). Implement. `scripts/check.sh`. Commit
      `fix(scripts): bench-idle-mem's thread lines and its folder quoting` (`Refs #139`).

## Task 9: the idle gate counts the tray (#420)

- **Files:**
  - Modify: `scripts/bench-common.sh`, `scripts/bench-idle-mem.sh`, `scripts/release-gate.sh`,
    `scripts/tests/bench-common.test.sh`, `scripts/tests/bench-idle-mem.test.sh`,
    `scripts/tests/release-gate.fixture.sh`, `scripts/tests/release-gate.test.sh`,
    `scripts/tests/release-gate-inputs.test.sh` (its seam list),
    `docs/superpowers/specs/2026-12-04-agent-terminal-design.md` §6.
- **Interfaces:**
  - `private_bus_start` (bench-common) writes `$JROOT/bench-bus.conf` (decision 6), then starts
    `"${BENCH_DBUS_DAEMON:-dbus-daemon}" --nofork --config-file=… --address=unix:path=$JROOT/run/bench-bus` in the
    background.
    - It waits for `listening_unix` (at most 5 s), sets `BENCH_BUS`, and appends
      `DBUS_SESSION_BUS_ADDRESS=$BENCH_BUS` to `JENV`.
    - It returns 1, naming the program, when the program is missing or never listens.
    - `BENCH_DBUS_DAEMON` joins release-gate's `SEAMS`, and the inputs suite's copy of that list.
  - bench-idle-mem.sh:
    - `TRAY_RUNS="${TRAY_RUNS:-1}"`;
    - with 1, `private_bus_start || exit 2` runs before `preflight`;
    - a missing tray pid gives an empty cpu (decision 7);
    - the header and the comment at :26–31 say what runs where.
  - release-gate's `threshold idle` reads `(server + client + tray)`, or
    `(server + client; tray NOT MEASURED, TRAY_RUNS=0)` when `${TRAY_RUNS:-1}` is 0.
  - Spec §6 Idle becomes: "at most 0.20% CPU over 30 s for the server, its tray helper and one client window with
    an idle shell. egui runs in reactive repaint mode, with no continuous redraw." The "not yet in the measurement"
    sentence goes.
- **Tests:**
  - `bench-common.test.sh`: a python stub daemon parses `--address=unix:path=P`, listens there, and blocks. Probe
    mode `PROBE_BUS=1` calls `private_bus_start` and writes `$BENCH_BUS`, `${JENV[*]}` and the stub's pid.
    - `t_private_bus_overrides_the_callers_and_dies_with_the_run`: the caller has
      `DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent/owner-bus`.
      - The address is under the probe's JROOT.
      - `"${JENV[@]}" printenv DBUS_SESSION_BUS_ADDRESS` (run in the probe) prints the private address.
      - After TERM, the stub's pid is dead and JROOT is gone.
    - `t_private_bus_without_a_daemon_fails_naming_it`.
  - `bench-idle-mem.test.sh`, `t_a_tray_run_without_a_daemon_is_unfit`: a throwaway repo (as
    `t_missing_requirement_leaves_no_temp_dir` builds), stub files for `require`, and
    `BENCH_DBUS_DAEMON=no-such-daemon`.
    - With TRAY_RUNS unset, rc is 2, the message names `no-such-daemon`, nothing says `preflight:`, and TMPDIR is
      empty.
    - Adversarial: with `TRAY_RUNS=0`, it gets past that point and stops at a `preflight:` refusal, from a
      powersave `GOVERNOR_FILE`.
  - Fixture: the idle stub's line reads `server + client + tray`. `t_summary_headlines` asserts the idle row's new
    threshold, and with `TRAY_RUNS=0` the NOT MEASURED form.
- [ ] Fail first, then implement. Run a headless real-daemon check: in a scratch script that sources bench-common
      without `BENCH_HEADLESS`, call `private_bus_start`; then `dbus-send --bus="$BENCH_BUS" --print-reply
      --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames` answers; then `exit`, and `pgrep -f bench-bus`
      finds nothing. Record it in the ledger.
- [ ] `scripts/check.sh`. Commit `feat(scripts): the idle gate counts the tray, on a private session bus`
      (`Refs #420`; the body names the spec sentence it drops).

## Task 10: bench-ab's untested paths (#78)

- **Files:** Create `scripts/tests/bench-headless.test.sh`. Modify `scripts/tests/bench-ab.test.sh`.
- [ ] First, a move: `headless_stubs`, `headless` and the four `t_headless_*` tests (bench-ab.test.sh:185–268) go to
      the new suite, with its own small repo setup (git init, copy scripts). Names and assertions are kept, and the
      counts are equal before and after. Commit `test(scripts): bench-headless.sh's tests get their own suite`
      (`Refs #78`).
- **Tests (`bench-ab.test.sh`):** `ab` passes `TMPDIR="$TMP/<case>/tmp"`; the build stub gains `FAIL_HEAD=1`, and
  the headless stub `HEADLESS_RC`.
  - `t_ab_removes_its_temp_dir`: after success, after a failed base build and after a failed headless run, TMPDIR
    is empty.
  - `t_ab_failing_head_build_exits_with_its_code_and_cleans_up`: rc 7, worktree list unchanged, no headless log.
  - `t_ab_failing_headless_exits_with_its_code`: `HEADLESS_RC=3` gives rc 3, and the worktree list is unchanged.
  - `t_ab_passes_rounds_through`: `ROUNDS=3` gives `ROUNDS=3` in the headless log.
  - `t_ab_never_runs_git_outside_the_build_worktree` also asserts the `rm -rf` fallback (bench-ab.sh:76–80):
    `$W/target/ab/src` is gone, and the worktree list equals the one before.
- [ ] Each passes at HEAD. Show each failing once against a named break:
      - `rm -rf "$TMPD"` dropped;
      - the `rm -rf "$SRC"` fallback dropped;
      - `ROUNDS="${ROUNDS:-5}"` hard-coded to 5.

      Revert. `scripts/check.sh`. Commit `test(scripts): bench-ab's temp dir, failure and override paths`
      (`Refs #78`).

## Task 11: the desktop entry escapes `%` (#274)

- **Files:** Modify `scripts/install-desktop.sh`, `scripts/tests/install-desktop.test.sh`.
- **Requirement:** `Exec="${bin//%/%%}"`. The comment at :69 says `%` is escaped, and why.
- **Tests:** `t_percent_in_the_path_is_doubled`:
  - `$TMP/50% dir/jetty` gives exactly `Exec="$TMP/50%% dir/jetty"`;
  - adversarial: `$TMP/%f/jetty` gives `%%f` (else a field code).
- [ ] Fail first, then implement. `scripts/check.sh`. Commit
      `fix(scripts): the desktop entry escapes a percent sign in Exec` (`Refs #274`).

## Task 12: the overnight run takes the review's quiet-machine baselines (#528)

- **Files:** Modify `scripts/perf-overnight.sh`, `scripts/tests/perf-overnight.test.sh`.
- **Interfaces:** the steps, in decision 13's order:
  - `bench-headless-preview`: `A=… ROUNDS=5 PREVIEW=1 OUT="$RUN/bench-headless-preview" bash "$S/bench-headless.sh"`;
  - `thread-stats-preview`: `"$BIN/jetty-drainbench" --runs 5 --thread-stats --preview "$DATA"`;
  - `ab-replay`, `ab-proc-cwd`, `ab-tray-update`: `BENCH=jetty-agents/replay` (then `jetty-platform/proc_cwd`,
    `jetty-tray/update`) `ROUNDS=5 bash "$S/bench-ab.sh" HEAD`;
  - `flood-echo`: 3 runs of `$CARGO test --release -p jetty-server --test flood_echo -- --ignored --nocapture`,
    through `one`.

  The header lists each, with the issue it feeds (#469, #131, #540). Check that every bench target exists in
  `Cargo.toml`: `[[bench]]` `replay`, `proc_cwd` and `update`.
- **Tests:** the stub logs `BENCH=… ROUNDS=… PREVIEW=…` before `CALLGRAPH=…`, which stays last.
  - `HEADLESS_ROWS`, and the dry-run's expected list, gain the six names in order.
  - `t_full_run…` expects 18 PASS/DONE rows; `calls` is unchanged, and `03-bench-headless.txt` still exists.
  - `t_new_baselines_run_as_the_review_asked`:
    - one `bench-headless … PREVIEW=1` line;
    - `--runs 5 --thread-stats --preview $T/data`;
    - three `bench-ab HEAD BENCH=<each> ROUNDS=5`;
    - exactly three `cargo test --release -p jetty-server --test flood_echo -- --ignored --nocapture`.
  - Adversarial: `BENCH_AB_RC=1` makes `ab-replay` ERROR, and `flood-echo` still runs.
- [ ] Fail first, then implement. Run `scripts/perf-overnight.sh --dry-run` in the worktree, and paste its list into
      the ledger. `scripts/check.sh`. Commit
      `feat(scripts): the overnight run takes the review's quiet-machine baselines` (`Refs #528 #540 #469`).

## Task 13: `search_10k_x_200` cannot time an early return (#139)

- **Files:** Modify `crates/jetty-term/benches/pipeline.rs` (the `select` setup, :282–299).
- **Requirement:** before `bench_function("search_10k_x_200")`, run the bench's loop once, untimed. Assert that it
  ends `Done(None)`, and that it took at least `(history + rows) / 512` chunks, so every line was visited. The
  assert messages say what each guards.
- [ ] Show it failing: the query `"needle"` → `"abc"` panics with the message in
      `cargo bench -p jetty-term --bench pipeline -- --test select/`. Revert; that command passes. If the vt-handoff
      plan has changed `search_chunk`'s signature, follow it and add a ruling. `scripts/check.sh`. Commit
      `test(jetty-term): the search bench asserts it visits every line` (`Refs #139`).

## Task 14: a bench id for a glyph-atlas miss (#398)

- **Files:** Modify `crates/jetty-render/benches/prepare.rs` (the second group, and the module doc's list of ids).
- **Requirement:** `prepare/atlas_miss_200x50`, in the second group (3 s, as the cold-renderer ids).
  - Untimed, per iteration: `res.shared.set_font(&FontSettings::default(), 1.0)` (decision 12), then `mark_clean`.
  - Timed: `res.prepare(term, …, &mut grid, vp)`.
  - Untimed afterwards: assert `stats.glyphs_rasterized > 0` and `stats.rows_rebuilt == u32::from(ROWS)`, then the
    queue flush.
  - The module doc says to read it against `prepare/full_200x50`; the difference is the miss cost.
- [ ] Show the assert failing with the `set_font` call removed:
      `cargo bench -p jetty-render --bench prepare -- --test prepare/atlas_miss`. That needs an adapter; without
      one, write NOT MEASURED in the ledger. Restore. `scripts/check.sh`. Commit
      `test(jetty-render): a bench id for a glyph-atlas miss` (`Refs #398`). `step_criterion` already runs `prepare`,
      so the overnight run gets the id.

## Task 15: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Run `git log --oneline <old-base>..main -- scripts
      crates/jetty-term crates/jetty-render docs/superpowers/specs`, and re-read each change against this plan's
      files. Gate-health (`run-all.sh`, #267) and vt-handoff (jetty-term search) are the likely overlaps, and
      tab-bar-feedback (the spec) if it landed. Rebuild. `scripts/check.sh` with every count, and the untouched
      check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts and times, each ruling. Commit
      `docs(plans): the bench tooling plan's ledger of rulings` (`Refs #79`).
- [ ] Retire this plan, per `specs-and-plans.md`, walking it section by section.
  - What shipped lives in the script headers and the spec.
  - The decisions live in the commit messages.
  - Open items go to their issues, as below.
  - Delete this file; `git grep -n 2026-12-14-bench-tooling` finds nothing.
  - Commit `docs(plans): retire the bench tooling plan`; its message names the ledger commit's sha, which holds the
    last version.
- [ ] Land with `scripts/land.sh` (it prints `land: LANDED <sha> on main`). Remove the worktree and the
      `plan/bench-tooling` branch.
- [ ] Close each issue with `gh issue close N --comment "landed in <sha>: <one line>"`: #79, #273, #78, #275, #272,
      #274, #528, #420 and #398. The #398 comment says the number is read in the overnight run.
- [ ] Comment on the partly fixed ones:
  - #139: the three items landed, and `hooks.sock` and `next_trace_log` were already done. Left: latency-split's
    even-count fixture, its stage deltas through awk `print` (:199–201), and the logging helper (#494);
  - #267: the refusal setup landed, with Task 1's times. If gate-health's `run-all.sh` half has landed too
    (`gh issue view 267`), close #267; otherwise say that half is left.
- [ ] Comment on #404: this plan landed at `<sha>`, so the overnight run now includes:
  - TERM/HUP handling;
  - the binary env line;
  - the tray in the idle gate (budget unchanged; tray RSS still INFO, #131);
  - `prepare/atlas_miss_200x50`;
  - #528's six steps.

  Run it on a `main` at or after that sha.
- [ ] Report the ledger, the counts, and the owner checks left NOT MEASURED: the windowed tray run, and Task 14's
      bench if there was no adapter.

## Ledger of rulings

Base: `7e112d74` (plan start); rebased onto `9d395cc5` before closing (no overlap in `scripts`, `crates/jetty-term`,
`crates/jetty-render` or the spec). Task 0: `scripts/check.sh` green at the base. Run-all gave Passed: 253, Failed: 0;
cargo test gave 6334 passed, 0 failed, 40 ignored. `time bash scripts/tests/release-gate.test.sh`: Passed: 41, 12.7 s
at load 14.7. After Task 1 the two suites took 7.2 s and 6.6 s, run in parallel by run-all. Closing gate after the
rebase: run-all Passed: 299, Failed: 0; cargo test 6350 passed, 0 failed, 40 ignored; deny ok; the untouched list
printed nothing.

Pre-flight findings:
- renderer-opacity landed first and moved the atlas clear to `atlas/fonts.rs:121` (the plan cited `atlas.rs:233`).
  Task 14 followed the new path, with no behaviour change.
- vt-handoff landed first: `search_chunk` takes `SearchFrom` and returns `Chunk<_, SearchFrom>`. Task 13 followed that
  signature. The shims it left are #618, a second landing.
- gate-health's `run-all.sh` half of #267 had already landed (3257c3b4).

Rulings (deviation, reason, cost if wrong):
- #618 lands separately after this plan. It edits `crates/jetty-vt`, `crates/jetty-term/src` and `crates/jetty-server`,
  which this plan's untouched check forbids. Cost: one more `land.sh` run.
- The reference Alacritty runs on `--config-file /dev/null` with live reload off. That is in bench-idle-mem (the owner's
  ask) and also in bench-slice's two starts (ruling), with the flags kept in one array, `ALACRITTY_ARGS`. Cost: the
  slice reference throughput moves to Alacritty's defaults; one revert.
- Release-gate output quoting: `quote` leaves `,` and `=` bare, so env.txt reads `JETTY_LOG=debug,jetty=trace`, not the
  plan's `'debug,jetty=trace'`. Cost: one test string.
- `JETTY_PLATFORM_REDIRECT_CHILD` (read in an inline test module), `VISUAL`, `EDITOR` and `CLAUDE_CONFIG_DIR` are
  unrecorded, each with its reason. Cost: an agent-idle run with a non-default Claude folder is not flagged; one word to
  move.
- Library-read GPU and driver variables are hand-listed in `BINARY_ENV`: `DRI_PRIME`, `MESA_LOADER_DRIVER_OVERRIDE`,
  `MESA_VK_DEVICE_SELECT`, `VK_ICD_FILENAMES`, `VK_DRIVER_FILES`, `__NV_PRIME_RENDER_OFFLOAD`, `WGPU_BACKEND`, and
  wgpu's cost and adapter flags (`WGPU_VALIDATION`, `WGPU_DEBUG`, `WGPU_GPU_BASED_VALIDATION`,
  `WGPU_DISCARD_HAL_LABELS`, `WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER`, `WGPU_STRICT_WEBGPU_COMPLIANCE`,
  `WGPU_GLES_MINOR_VERSION`, `WGPU_GL_DEBUG_FNS`). #273's aim is anything that can change the numbers, and the scanner
  cannot see library reads. The Mesa, Vulkan-loader and NVIDIA effects come from their documentation: NOT MEASURED
  here. Cost: extra names on the first line when set.
- `JETTY_TRAY` is unrecorded, not in `BINARY_ENV` as the plan said. The gate scripts set it (`jetty_server_start` from
  `BENCH_TRAY`; the latency probe sets 0), so a caller's value never reaches a measured binary. Cost: one list line.
- Review Focus 5's quoting also covers bench-slice.sh's and profile-windowed.sh's command strings. A fail-closed scan
  guards them, and `jetty_config` refuses a control character. Cost: an hour.
- `TRAY_RUNS` other than 0 or 1 exits 2. `jetty_server_start` refuses a tray without the private bus, and sourcing
  bench-common clears a caller's `BENCH_BUS`. Release-gate refuses a set `BENCH_TRAY`, and refuses a missing bus daemon
  when the tray runs, before the build. Cost: an owner who set `BENCH_TRAY` gets a refusal instead of a late exit 2.
- The idle gate pre-seeds the tray's hint record (`tray`, `notifications`) in its private state, so the "no system
  tray" notice's 6 s expiry repaint cannot land in the measured window. Cost: one file in a private dir.
- The search bench's chunk floor is `div_ceil`, not the plan's floor division. The bench's lines are one row each, so a
  full search takes exactly `ceil(lines / 512)` calls; the floor would pass a search that stopped one chunk early.
  Cost: the bench panics if its payload ever wraps (its comment says why).
- Three suites split past 400 lines: release-gate (Task 1), bench-headless out of bench-ab (Task 10) and bench-common
  (after Tasks 6–9). perf-overnight's suite stayed at 351 lines, so it was not split.
- Left as they are: preflight maps a non-interrupted 129 or 143 to 2, and a build exiting 129 or 143 without a trapped
  signal exits 2 (both stop the run, as their headers say); `mark_clean` stays in the atlas-miss bench (the plan asks
  for it; the epoch bump drives the rebuild).

Owner checks NOT MEASURED here: the windowed tray run on the owner's desktop (no second icon in the real tray), and
every real gate run (#404). The atlas-miss bench ran on this machine's adapter: `--test prepare/atlas_miss` panicked
without the clear and passed with it.
