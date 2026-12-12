# Latency Probe Target Split Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `tools/jetty-latency-probe/src/target.rs` (1,467 lines at e2722e68) becomes a module root with one module
per terminal under test, a shared `process` module and an `error` module. The tool's command line, its output, the
files it writes, and every existing test stay the same.

**Architecture:**
- **`target.rs` stays the module root.** This crate puts a module's root in `x.rs` and its children in `x/`, as
  `probe.rs` + `probe/error.rs` and `capture.rs` + `capture/` do. The root keeps `PRESETS`, `SHELL`, `Launches`,
  `Launcher`, the `Target` enum (the parsed choice), `Running`, and the `Launch`/`Alive` impls. Each `Target`
  method is one `match` whose arms are one-line calls into the target's module.
- **`target/error.rs`:** `TargetError`, `copy_note` and `TargetError::io`, unchanged.
- **`target/process.rs`:** what every target shares. That is `CommandLine`, `command`, the `/proc/net/unix`
  predicates, and `Children`: start a child, wait for a socket, check that the children are alive, and kill each
  child's process group in reverse start order. `Children` also kills on drop.
- **`target/alacritty.rs`, `spike.rs`, `command.rs`, `jetty.rs`:** each holds its paths, its argument lines, and
  its `preset`, `check` and `spawn`. Spike's socket naming and Jetty's trace numbering are `impl Launches` blocks
  in their own modules: a child module can read its parent's private fields.
- **`Running` loses its three Jetty-only `Option` fields.** It holds `children: process::Children` and
  `trace: Option<jetty::Trace>`. A `Trace` holds the log copy, the sample log and the private root.
- **Not changed:** `src/linux.rs` (the CLI and every print), `src/lib.rs`, `src/measure.rs`, `tests/live.rs`, the
  public paths under `jetty_latency_probe::target`, `TargetError`'s variants and messages, and every file name
  the scripts read.

**Tech Stack:** Rust 1.100, edition 2024; `rustix` (process-group kill), `tempfile`, `thiserror`. No new
dependency. Linux only (the crate is `#![cfg(target_os = "linux")]`).

**Spec:** issue #140 and its two comments (`gh issue view 140 --comments`). The `conn.rs` half landed with plan
17. The review-notes comment proposes "one module per target, each implementing `Launch` and returning its own
`Running`, plus a `process` module". This plan keeps the modules and the `process` module, and makes one change,
argued in the first decision row below. Related: #9 (target lifecycle test gaps; this plan closes one of them),
#8 (cites `target.rs:857`, which moves). **Binding:** `docs/engineering/standards.md` §1.3, §2, §3.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How a target's launch is dispatched (deviates from #140's comment) | One `Launch` impl (`Launcher`) wraps the four-variant `Target`. `label`, `check` and `spawn` each `match` on it, with all the per-target code inline. | Keep the enum as the single dispatcher. Each arm is a one-line call into the target's module, and every per-target line moves into that module. Why: `measure::compare` takes `(&L, &L)`, so A and B are one type, and `linux.rs` picks both from strings at run time. `linux.rs` also compares them (`b != a`), and checks and identifies them before the capture opens. The enum is the run-time choice either way. | #140's literal shape needs four `Launch` impls with their own `Running` types. That means a `dyn` layer (`Launch` has an associated `Running`, and `Alive::stop(self)` needs `Sized`, so a boxed adapter is required) or a 16-way match in `linux.rs`. It also needs §1.3's conformance suite for a multi-impl trait, which needs a display for three of the four targets. `linux.rs` and `measure.rs` would change. The only gain: a fifth target touches its own module plus `PRESETS` instead of four one-line arms. |
| Where Jetty's per-launch state lives | `Running` has three `Option` fields (`trace_copy`, `sample_log`, `private_root`), all `None` for the other targets. | One `Option<jetty::Trace>`. `Trace::finish(self)` copies the logs and then drops the private root. `Running::shutdown` kills the children, then `take()`s and finishes the trace. The order is the same as today: kill, copy, remove. | A boxed `dyn` per-launch hook: a trait with one impl. Three `Option`s: the issue's complaint stays. |
| Where the `/proc/net/unix` predicates live | Inline beside the launch code. | `process.rs`, beside `wait_for_socket`. One file knows the table's columns. | Each beside its target: the column layout is described twice. |
| `TargetError` | One public enum, used by `measure.rs`. | Moves whole to `target/error.rs` (the `probe/error.rs` pattern). No variant or message changes. Task 1 pins every message first. | One enum per target: `measure.rs`'s signatures and the messages would change. That is beyond a restructuring. |
| One gap from #9, "server cleanup when the spike client fails to spawn" | Untested. | Task 4 tests it without a display. A fake server script stays alive, and the test binds the launch's abstract socket itself. The other #9 gap, "kill of grandchildren", stays in #9. A grandchild's death after `SIGKILL` cannot be observed without polling, or a pidfd or subreaper this crate does not have. | Leave both to #9. Or add a polling test, which the standards forbid. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh probe-split` (`~/Solutions/jetty-probe-split`, branch
  `plan/probe-split`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit. Report counts ("Passed: N, Failed: 0"). If the
  keeper tests fail on a missing `target/debug/jetty-keeper.d`, that is #436: run
  `cargo build -p jetty-keeper-app` once and re-run.
- **A characterization test** pins code that already works, so it passes at once. Show it failing once against a
  deliberate break of the unit (the break is named in the step or in the ledger), then revert the break.
- Conventional Commits, scope `jetty-latency-probe` (`refactor(jetty-latency-probe): …`,
  `test(jetty-latency-probe): …`). Stage by path. Task 5's last commit carries `Fixes #140`. Task 4's spike test
  commit carries `Refs #9`.
- **A restructuring.** One cut per task, and the build and the crate's tests stay green at every commit.
  - No behaviour change.
  - A moved function keeps its body. Only paths and visibility change (`pub(super)`), plus the `Running`
    constructor changes that Tasks 2 and 5 name.
  - A moved test keeps its name and assertions. Only its `use` lines and the `Running` and `Children`
    constructors listed in its task change.
  - A difference found on the way is pinned by a test of today's behaviour and recorded as a ruling. A bug found
    is a new issue, not a fix.
- **Untouched:** `git diff main...HEAD -- tools/jetty-latency-probe/src/linux.rs tools/jetty-latency-probe/src/lib.rs
  tools/jetty-latency-probe/src/measure.rs tools/jetty-latency-probe/tests scripts` prints nothing at every task.
  The CLI, the prints, the re-exports, the `Launch`/`Alive` ports and the scripts all live there. If a task finds
  it must touch them, stop and record a ruling.
- Standards: no `unwrap`/`expect` outside tests; `thiserror` errors; no sleep as synchronisation in a test (wait
  on a reaped child, a blocking read, or a returned call). The production poll in `wait_for_socket` stays as it
  is. ADR-0006 vocabulary. Every file's non-test code stays under about 400 lines. A module whose tests outweigh
  its code loads them from `<module>/tests.rs` (§3).
- Keep a ledger of rulings (deviation, reason, cost if wrong). At the end, write it into this file as
  "## Ledger of rulings" and report it.
- The closing task (Task 6): rebase onto `main` (look for other plans that touched the same files),
  `scripts/check.sh` green with counts, then the session lands itself with `scripts/land.sh`, comments on (and
  closes) the issues with the landed sha, and removes its worktree and branch.

## Review Focus

1. **The Jetty launch's step order.** The private root is held before anything starts. The root is prepared
   before the launch count is taken, so a failed prepare takes no number. A failure after the count names its
   `jetty-<n>.log` and reports a failed copy. The two moved `a_failed_jetty_launch_*` tests pin the failures, and
   Task 5's `finishing_a_trace_copies_the_logs_before_the_private_root_goes` pins the copy-then-remove order.
2. **Kill on every path, client before server.** `running_drop_kills_and_reaps_children` (moved, Task 2) and
   `Children`'s own drop pin it. Task 4's `a_failed_spike_client_takes_its_server_down` pins the early-return path.
3. **What the scripts and the user read.** Error messages are pinned by Task 1. The trace folder and file names
   are pinned by the moved `jetty_preset_resolves_release_binaries` and `a_launch_numbers_its_probe_log_like_its_jetty_log`.
   The `injected=` line belongs to `measure.rs`, which is untouched. `scripts/latency-split.sh` and
   `scripts/perf-latency.sh` depend on those outputs, not on the source layout (Task 0 confirms).
4. **The `--alacritty` pin and `PATH` lookup.** `with_alacritty`, `resolve_program` and `identify`'s "not found"
   line are pinned by the moved tests, and Task 3 adds `check`.
5. **Real launches with a display** (Alacritty, a spike or Jetty client window). Only the ignored live tests
   reach these. This session cannot run them (screen-share dialog, uinput). The closing report names
   `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture` and
   `LATENCY_TARGET=jetty REFRESH_HZ=<hz> scripts/perf-latency.sh` as the owner's checks: NOT MEASURED here.

## Out of scope

- `measure.rs` (1,202 lines) and #9's other bullets: the spike readiness check's missing listen flag, the pid
  reuse window, a spike window outliving its shell, SIGHUP, the live tests' signal handler, Alacritty's user
  config, and the grandchild kill test.
- #8's targets surviving SIGKILL of the probe (needs `PR_SET_PDEATHSIG` or a watcher process).
- A conformance suite for `Launch`. Its second impl is `measure.rs`'s test fake.
- `copy_note` and the tests' `chain` both walk an error's sources. They stay apart: one is production
  formatting, the other a test helper.

## File structure (after Task 5)

| File | Holds | Public paths it keeps |
|---|---|---|
| `src/target.rs` | Module doc (shell command, process groups), `PRESETS`, `SHELL`, `Launches` (struct, `launcher`), `Launcher`, `Target` (`preset`, `with_alacritty`, `parse`, `label`, `identify`, `check`, `spawn`), `Running`, `impl Launch for Launcher`, `impl Alive for Running`, `Drop for Running` | `target::{PRESETS, BUNDLED_ALACRITTY, TargetError, Launches, Launcher, Target, CommandLine, Running}` via `pub use` |
| `src/target/error.rs` | `TargetError`, `copy_note`, `TargetError::io` (`pub(super)`) | |
| `src/target/process.rs` | `CommandLine`, `command`, `READY_TIMEOUT`, `READY_POLL`, `Children`, `socket_listed`, `path_socket_listening` | |
| `src/target/alacritty.rs` | `BUNDLED_ALACRITTY`, `ALACRITTY_NO_BLINK`, `ALACRITTY_MAXIMIZED`, `program_exists`, `resolve_program`, `version_line`, `first_line`, `alacritty_line`, `preset`, `check`, `identify`, `spawn` | |
| `src/target/spike.rs` | `SPIKE_SERVER`, `SPIKE_CLIENT`, `spike_server_line`, `spike_client_line`, `impl Launches { fn socket_name }`, `preset`, `check`, `spawn` | |
| `src/target/command.rs` | `command_line`, `spawn` | |
| `src/target/jetty.rs` | `JETTY_*` constants (`JETTY_BUILD` is `pub(super)` for `error.rs`), `impl Launches { fn next_trace_logs }`, `jetty_server_line`, `jetty_client_line`, `jetty_env`, `trace_logs`, `copy_launch_logs`, `jetty_config_toml`, `prepare_jetty_root`, `Trace`, `preset`, `check`, `spawn` | |
| `src/target/test_support.rs` | `#[cfg(test)]`: `chain`, `strings`, `sleeper` (`pub(super)`) | |

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh` and stop if it is not green. Record its counts and
      `cargo test -p jetty-latency-probe --lib` (131 passed at e2722e68) in the ledger.
- [ ] Check that nothing has moved under this plan:
      `git log --oneline e2722e68..main -- tools/jetty-latency-probe scripts/perf-latency.sh scripts/latency-split.sh`.
      For each commit listed, read its diff and adjust the tasks below with a ruling.
- [ ] Re-locate what the tasks name.
      - `wc -l tools/jetty-latency-probe/src/target.rs`: 1467.
      - `grep -c '#\[test\]' tools/jetty-latency-probe/src/target.rs`: 32.
      - `grep -n '^pub \|^    pub fn' tools/jetty-latency-probe/src/target.rs`: `PRESETS`, `BUNDLED_ALACRITTY`,
        `TargetError`, `Launches` + `launcher`, `Launcher`, `Target` + 7 methods, `CommandLine`, `Running` +
        `check_alive`.
      - The issue's anchors: `Target` at 263, the `match`es at 366, 407 and 448, `impl Launch for Launcher` at
        519, `Running` at 766, `shutdown` at 857.
- [ ] Confirm the external users, which must compile unchanged:
      `git grep -n 'target::' tools/jetty-latency-probe` shows `linux.rs:20`, `lib.rs:33`, `measure.rs:11` and
      `:38`, and `tests/live.rs:16`.
- [ ] Confirm no script or live doc depends on the file's layout:
      `git grep -n 'target\.rs\|src/target' -- scripts docs ':!docs/superpowers/plans'` prints nothing.
      `git grep -n 'latency-trace\|jetty-<n>\|probe-<n>' scripts` shows only output paths
      (`scripts/perf-latency.sh`, `scripts/latency-split.sh`). Record both outputs.

## Task 1: Pin the error messages; `TargetError` moves to `target/error.rs`

- **Files:** Create `tools/jetty-latency-probe/src/target/error.rs`, `src/target/test_support.rs`. Modify
  `src/target.rs`.
- **Requirement:** First, one test pins the `Display` of every `TargetError` variant at today's code. Then the
  enum, `copy_note` and `TargetError::io` (now `pub(super)`) move to `error.rs`, re-exported as
  `target::TargetError`. `JETTY_BUILD` stays in `target.rs` until Task 5, and `error.rs` imports it from `super`.
  `chain` and `strings` move from the test module to `test_support.rs`.
- **Interfaces:** Produces `pub use error::TargetError;` and `pub(super) fn TargetError::io(context: &'static str)
  -> impl FnOnce(io::Error) -> TargetError`. Tests in later tasks use
  `test_support::{chain, strings}`.
- **Tests:** `every_target_error_reads_as_before` (in `error.rs` after the move). State: values built in the test.
  `Exited` takes `ExitStatus::from_raw(256)` (`std::os::unix::process::ExitStatusExt`); the `io::Error` sources
  are `io::Error::other("disk full")`. One `assert_eq!` on `to_string()` per case:
  - `AlacrittyNotFound { bin: "/x/alacritty" }` →
    ``alacritty not found (looked for `/x/alacritty`); install it or build the spike benchmark tools (spike/bench/README.md)``
  - `SpikeNotFound { server: "/s", client: "/c" }` → ``spike binaries not found (/s, /c); run `cd spike && cargo build --release` ``
  - `JettyNotFound { server: "/s", client: "/c" }` →
    `jetty binaries not found (/s, /c); build them with scripts/perf-latency.sh, which builds each app alone (build_release_apps in scripts/bench-common.sh)`
  - `Spawn { name: "jetty-server", program: "/x" }` → `starting jetty-server (/x)`
  - `Exited { name: "jetty", status }` → `jetty exited early (exit status: 1)`
  - `NotListening { server: "spike-server", within: 5 s }` → `spike-server did not start listening within 5s`
  - `Io { context: "reading /proc/net/unix" }` → `reading /proc/net/unix`
  - `SampleLog { path: "/t/probe-1.log" }` → `writing the samples to /t/probe-1.log`
  - `CopyLogs { to: "/t/jetty-1.log" }` → `copying the Jetty logs to /t/jetty-1.log`
  - Adversarial, `copy_note`'s two branches:
    - `JettyLaunch { log: "/t/jetty-1.log", copy: None, .. }` →
      `launching Jetty failed; the server and client logs are copied to /t/jetty-1.log`
    - The same with `copy: Some(CopyLogs { to: "/t/jetty-1.log", source: disk full })` → the same text, then
      ` (but copying the Jetty logs to /t/jetty-1.log: disk full)`. This shows that the copy's source is
      appended.
- [ ] Write the test in `target.rs`'s test module. Run
      `cargo test -p jetty-latency-probe --lib every_target_error`: 1 passed. Show it failing once by deleting
      `copy_note`'s `while` loop, then restore.
- [ ] Commit: `test(jetty-latency-probe): pin every target error's message` (`Refs #140`).
- [ ] Move the enum and its helpers, and the test with them. Create `test_support.rs`. Run
      `cargo test -p jetty-latency-probe --lib target::`: 33 passed (32 + 1).
- [ ] Run the untouched-files check and `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the target error moves to its own module` (`Refs #140`).

## Task 2: `target/process.rs`, what every launch shares

- **Files:** Create `tools/jetty-latency-probe/src/target/process.rs`. Modify `src/target.rs`,
  `src/target/test_support.rs`.
- **Requirement:**
  - `CommandLine` (with `new`), `command`, `READY_TIMEOUT`, `READY_POLL`, `socket_listed` and
    `path_socket_listening` move here unchanged.
  - `Children` takes over `Running::start`, `Running::wait_for_socket`, `Running::check_alive`'s loop, and the
    kill half of `Running::shutdown`, with the comment on group ids. Each is moved, not rewritten.
  - `Children` implements `Drop` by `kill_all`. `Running`'s first field becomes `children: process::Children`;
    the three `Option` fields stay until Task 5.
  - `Running::check_alive` stays `pub` and delegates. `Running::shutdown` calls `self.children.kill_all()` and
    then copies the trace as today.
  - The `spawn` arms call `running.children.start(..)` and `running.children.wait_for_socket(..)`.
  - The process-group paragraph of `target.rs`'s module doc moves to `process.rs`'s module doc, and
    `target.rs`'s doc points to it.
- **Interfaces** (all `pub(super)` unless marked):
  - `pub struct CommandLine { pub program: OsString, pub args: Vec<OsString> }`, re-exported as
    `target::CommandLine`.
  - `fn command(line: &CommandLine, env: &[(OsString, OsString)]) -> Command`.
  - `#[derive(Default)] struct Children { list: Vec<(String, Child)> }`
    - `fn start(&mut self, name: &str, line: &CommandLine, env: &[(OsString, OsString)], log: Option<&Path>) -> Result<(), TargetError>`
    - `fn wait_for_socket(&mut self, server: &str, listening: impl Fn(&str) -> bool) -> Result<(), TargetError>`
    - `fn check_alive(&mut self) -> Result<(), TargetError>`
    - `fn kill_all(&mut self)`: last started first, group kill, then a fallback kill of the child alone, then
      `wait`. It is idempotent.
  - `fn socket_listed(table: &str, name: &str) -> bool` and `fn path_socket_listening(table: &str, path: &Path) -> bool`.
- **Tests** (in `process.rs`):
  - Moved unchanged: `path_socket_listening_requires_listen_flag`, `listening_abstract_socket_is_found`.
  - Moved with its constructor changed: `running_drop_kills_and_reaps_children`. It builds
    `Running { children: Children { list: vec![..] }, .. }` with the three `Option` fields `None` as today (a test
    in `target.rs` cannot see `Children::list`), and its assertions stay the same. `sleeper` moves to
    `test_support.rs`.
  - Staying in `target.rs`, constructor changed only (`children: Vec::new()` becomes `Children::default()`):
    `stop_reports_logs_it_could_not_copy` and `samples_are_written_to_the_launch_probe_log`.
  - New, each on children built in the test. "A reaped child" is a `/bin/true` child on which the test called
    `wait()` before adding it to the list; after that, `try_wait` returns its status, with no sleep.
    - `check_alive_names_the_child_that_exited`: list `[("live", sleeper()), ("done", reaped)]` →
      `Err(Exited { name: "done", status })` with `status.success()`. Adversarial: the dead child is second,
      behind a live one.
    - `wait_for_socket_asks_the_children_before_the_table`: with a reaped child and `listening = |_| true` →
      `Err(Exited { .. })`. With no children → `Ok(())`. Show it failing once by reading the table before
      `check_alive`.
    - `start_sends_stderr_to_the_log_with_the_env_added`: `sh -c 'printf "%s %s" "$PROBE_TEST_VAR" "${PATH:+path}" >&2'`,
      env `[("PROBE_TEST_VAR", "set")]`, a temp log. Then `wait()` on `list[0]` and read the log: `set path`.
      Adversarial: the inherited environment survives the added one.
    - `start_names_the_child_and_program_that_failed`: program `/nonexistent/x` →
      `Err(Spawn { name: "srv", program: "/nonexistent/x", .. })` and `list` is empty. Adversarial: a log in a
      missing folder → `Err(Io { context: "creating a child's log", .. })`, with nothing started.
- [ ] Write the four new tests against the planned interface. Run `cargo test -p jetty-latency-probe --lib process`:
      it fails to compile (no `target::process`).
- [ ] Move the code and the tests. Run `cargo test -p jetty-latency-probe --lib target::`: 37 passed (33 + 4).
      Show each new test failing once against its break (the env, the order, the skipped child, the error kind),
      then revert.
- [ ] Run the untouched-files check, `wc -l` on `target.rs` and `process.rs`, and `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the processes a launch starts are one shared type` (`Refs #140`).

## Task 3: `target/alacritty.rs`

- **Files:** Create `tools/jetty-latency-probe/src/target/alacritty.rs`. Modify `src/target.rs`.
- **Requirement:** Everything Alacritty-only moves here.
  - `Target::preset("alacritty")` becomes `alacritty::preset(repo_root)`, which keeps the bundled-or-`PATH`
    choice.
  - `Target::identify`'s body becomes `alacritty::identify(bin)`. The `let … else` that returns `None` for other
    targets stays in `Target::identify`.
  - `Target::check`'s first arm becomes `alacritty::check(bin)`, and the `spawn` arm becomes
    `alacritty::spawn(bin, maximized)`.
  - `with_alacritty` stays on `Target`.
  - `pub use alacritty::BUNDLED_ALACRITTY;` keeps the public path.
- **Interfaces** (`pub(super)`): `fn preset(repo_root: &Path) -> Target`;
  `fn check(bin: &Path) -> Result<(), TargetError>`; `fn identify(bin: &Path) -> String`;
  `fn spawn(bin: &Path, maximized: bool) -> Result<Running, TargetError>`. Consumes `process::{Children, CommandLine}`
  and `super::SHELL`.
- **Tests:**
  - Moved unchanged: `alacritty_args_disable_blink_and_maximize`, `alacritty_no_maximize_keeps_blink_off`,
    `program_resolves_by_path_or_on_path_var`, `version_is_asked_with_dash_dash_version`,
    `version_output_is_its_first_line`.
  - These stay in `target.rs`, because they drive `Target`: `alacritty_preset_prefers_bundled_binary`,
    `explicit_alacritty_path_overrides_the_preset`, `only_alacritty_identifies_its_binary`.
  - New: `alacritty_check_reports_a_missing_binary`.
    - `/nonexistent/alacritty` → `Err(AlacrittyNotFound { bin })` with that path.
    - A bare name that is on no `PATH`, `latency-probe-no-such-terminal` → `AlacrittyNotFound`.
    - An existing temp file → `Ok(())`.
    - Adversarial: a path with a folder part is never searched on `PATH`.
- [ ] Write the new test. Run `cargo test -p jetty-latency-probe --lib alacritty_check`: it fails to compile.
- [ ] Move the code and the tests. Run `cargo test -p jetty-latency-probe --lib target::`: 38 passed. Show the new
      test failing once with `program_exists` inverted, then revert.
- [ ] Run the untouched-files check and `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the alacritty target is its own module` (`Refs #140`).

## Task 4: `target/spike.rs` and `target/command.rs`

- **Files:** Create `tools/jetty-latency-probe/src/target/spike.rs`, `src/target/command.rs`. Modify `src/target.rs`.
- **Requirement:**
  - Spike's paths, its two argument lines, `socket_name` (as `impl Launches` in `spike.rs`), `preset`, `check`
    and `spawn` move to `spike.rs`. `spawn` keeps today's order: the socket name is taken first (it counts even
    if the launch then fails), then the server starts, then the socket wait, then the client.
  - `command_line` and a `spawn` move to `command.rs`. `Target::check` keeps `Command` unchecked (`sh` reports a
    bad command).
- **Interfaces** (`pub(super)`):
  - `spike::preset(repo_root: &Path) -> Target`
  - `spike::check(server: &Path, client: &Path) -> Result<(), TargetError>`
  - `spike::spawn(launches: &Launches, server: &Path, client: &Path, maximized: bool) -> Result<Running, TargetError>`
  - `command::spawn(cmd: &str) -> Result<Running, TargetError>`
- **Tests:**
  - Moved unchanged: `spike_server_runs_cat_on_the_socket`, `spike_client_connects_and_maximizes_on_request` and
    `socket_names_are_unique` to `spike.rs`; `command_runs_through_sh` to `command.rs`. Staying in `target.rs`:
    `spike_preset_points_at_release_binaries`, `parse_falls_back_to_command`, `preset_names`.
  - New in `spike.rs`: `spike_check_wants_both_binaries`. Both missing → `SpikeNotFound`. Adversarial: the server
    exists but the client does not → `SpikeNotFound`, and the reverse too. Both exist → `Ok(())`.
  - New in `spike.rs`, the launch without a display. State:
    - A temp folder holding executable scripts `server.sh` and `client.sh`, each `#!/bin/sh` + `sleep 30`. Each
      ignores its arguments, and its command line holds the temp folder's path.
    - Create the scripts from a child `sh -c 'printf … > "$1" && chmod +x "$1"'`, not with `std::fs::write`. That
      way the test process never holds a writable descriptor of a file it later runs. If another test thread
      forks while one is open, the run fails with ETXTBSY.
    - A `Launches` with `sockets` set to 7000, so the launch's socket is `latency-probe-<test pid>-7000`.
    - A `std::os::unix::net::UnixListener` that the test binds on that abstract name
      (`std::os::linux::net::SocketAddrExt::from_abstract_name`, `bind_addr`). The table then lists it, and the
      wait returns.
    - A helper reads `/proc/*/cmdline` and returns the pids whose command line contains the temp folder's path.
    - The two tests:
      - `a_spike_launch_starts_the_client_once_the_server_listens`: `spike::spawn(…, server.sh, client.sh, false)`
        → `Ok(running)`, and `running.check_alive()` is `Ok`. After `drop(running)`, the helper finds no process.
        Show it failing once by not binding the listener: `Err(NotListening { server: "spike-server", .. })`
        after 5 s.
      - `a_failed_spike_client_takes_its_server_down` (#9): client `/nonexistent/spike_client` →
        `Err(Spawn { name: "spike_client", .. })`, and the helper finds no process. Deterministic: the server is
        the direct child, and `kill_all` reaps it before `spawn` returns. Show it failing once with `kill_all`
        made a no-op (the leftover `sleep 30` ends by itself), then revert.
- [ ] Write the three new tests. Run `cargo test -p jetty-latency-probe --lib spike`: it fails to compile.
- [ ] Move the code and the tests. Run `cargo test -p jetty-latency-probe --lib target::`: 41 passed. Show each
      new test failing as named, then revert.
- [ ] Run the untouched-files check and `scripts/check.sh`. Two commits:
      `refactor(jetty-latency-probe): the spike and command targets are their own modules` (`Refs #140`), and
      `test(jetty-latency-probe): a spike launch without a display, and its server's cleanup` (`Refs #9`). Each
      commit is green.

## Task 5: `target/jetty.rs`; `Running` holds one trace

- **Files:** Create `tools/jetty-latency-probe/src/target/jetty.rs` (and `src/target/jetty/tests.rs` if its tests
  outweigh its code). Modify `src/target.rs`, `src/target/error.rs` (the `JETTY_BUILD` import).
- **Requirement:**
  - Everything Jetty-only moves here: the `JETTY_*` constants, `next_trace_logs` (as `impl Launches`), the two
    lines, `jetty_env`, `trace_logs`, `copy_launch_logs`, `jetty_config_toml`, `prepare_jetty_root`, `preset`,
    `check` and `spawn`.
  - `Running` becomes `{ children: process::Children, trace: Option<jetty::Trace> }`.
  - `jetty::spawn` keeps today's order and errors step for step:
    1. Create the `TempDir`.
    2. Build `jetty_env` from the real `WAYLAND_DISPLAY` and `XDG_RUNTIME_DIR`.
    3. Run `prepare_jetty_root`. On failure: a plain `Io` error, the root is removed, and no number is taken.
    4. Take the number with `next_trace_logs`.
    5. Build `Running` with its `Trace`, then start the server, wait for the socket, and start the client.
    6. A failure in step 5 → `JettyLaunch { log, copy: running.shutdown().err(), source }`.
  - `Alive::record_samples` writes through the trace (`Ok(())` without one). `Running::shutdown` is
    `kill_all`, then `self.trace.take()` finished, so a second call does nothing.
  - `Target`'s three remaining `match`es (`preset`, `check`, `spawn`) are one call per arm, and `label` is one
    string per arm.
- **Interfaces** (`pub(super)`):
  - `jetty::preset(repo_root: &Path) -> Target`
  - `jetty::check(server: &Path, client: &Path) -> Result<(), TargetError>`
  - `jetty::spawn(launches: &Launches, server: &Path, client: &Path, trace_dir: &Path, maximized: bool) -> Result<Running, TargetError>`
  - `struct Trace { logs: Vec<PathBuf>, copy_to: PathBuf, sample_log: PathBuf, private_root: tempfile::TempDir }`.
    `private_root` comes last, with today's comment on why.
  - `Trace::record(&self, samples: &[SampleTimes]) -> Result<(), TargetError>`, whose failure is `SampleLog`.
  - `Trace::finish(self) -> Result<(), TargetError>`: it copies `logs` into `copy_to` (a failure is `CopyLogs`),
    then drops the root.
- **Tests:**
  - Moved unchanged: `jetty_env_turns_on_the_latency_trace`, `jetty_env_disables_the_tray_helper`,
    `jetty_env_is_private_and_wayland_absolute`, `launch_logs_are_copied_server_first_into_one_file`,
    `a_launch_numbers_its_probe_log_like_its_jetty_log`, `two_targets_in_one_run_share_the_launch_count`,
    `jetty_client_line_is_maximized`, `jetty_preset_config_loads_as_the_probe_shell`,
    `a_failed_jetty_launch_names_its_log`, `a_failed_jetty_launch_reports_a_failed_log_copy`.
  - Moved with their `Running` constructors changed and their assertions kept. They move here because only
    `jetty` sees `Trace`'s fields.
    - `stop_reports_logs_it_could_not_copy`: `trace: Some(Trace { logs: vec![], copy_to: <under a plain file>,
      sample_log: <temp>, private_root: TempDir::new() })`.
    - `samples_are_written_to_the_launch_probe_log`: traced, then `trace: None` for the untraced half.
  - Staying in `target.rs`: `jetty_preset_resolves_release_binaries`, `jetty_check_names_the_build_command`.
  - New:
    - `jetty_server_line_runs_in_the_foreground`: `["/r/jetty-server", "--foreground"]`.
    - `prepare_jetty_root_makes_a_private_runtime_dir_and_the_settings_file`. State: a temp root. After the call:
      - `run`'s mode is `& 0o777 == 0o700`
      - `state` is a folder
      - `cfg/jetty/config.toml` reads `jetty_config_toml()`
      - Adversarial: `run` already exists as a plain file →
        `Err(Io { context: "preparing Jetty's private directory", .. })`.
    - `a_failed_sample_write_names_the_probe_log`: `sample_log` in a missing folder → `Err(SampleLog { path })`
      with that path.
    - `finishing_a_trace_copies_the_logs_before_the_private_root_goes`. State: a `Trace` whose `logs` are
      `server.log` and `client.log` written inside its own `private_root`. After `finish()`, `copy_to` holds both
      logs in order and the root's path no longer exists. Show it failing once by dropping the root before the
      copy.
- [ ] Write the four new tests. Run `cargo test -p jetty-latency-probe --lib jetty`: it fails to compile.
- [ ] Move the code and the tests, and change `Running`. Run `cargo test -p jetty-latency-probe --lib target::`:
      45 passed. Run `cargo test -p jetty-latency-probe --lib`: 144 passed (131 + 13). Show each new test failing
      once, then revert.
- [ ] Structural checks; record their output:
      - `awk '/^pub struct Running/,/^}/' tools/jetty-latency-probe/src/target.rs` shows two fields.
      - `git grep -n 'trace_copy\|private_root: Option' tools/jetty-latency-probe/src` prints nothing.
      - `wc -l tools/jetty-latency-probe/src/target.rs tools/jetty-latency-probe/src/target/*.rs`: the non-test
        part of each file is under about 400 lines (count up to `#[cfg(test)]`).
      - `git grep -c '#\[test\]' tools/jetty-latency-probe/src/target.rs tools/jetty-latency-probe/src/target`
        sums to 45.
      - Run the untouched-files check.
- [ ] Run `scripts/check.sh`. Commit:
      `refactor(jetty-latency-probe): the jetty target is its own module; a launch holds one trace` (`Fixes #140`).

## Task 6: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Look for other work that touched the same files:
      `git log --oneline <old-base>..main -- tools/jetty-latency-probe scripts/perf-latency.sh scripts/latency-split.sh`.
      Re-read each such change against the moved code. Rebuild and run `scripts/check.sh`, recording every count.
      Re-run Task 5's structural checks and the untouched-files check.
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, and each ruling. Commit:
      `docs(plans): the latency probe split plan's ledger of rulings` (`Refs #140`).
- [ ] Land: `scripts/land.sh` from the worktree. It prints `land: LANDED <sha> on main`. Then remove the worktree
      and the `plan/probe-split` branch.
- [ ] Comment with the landed sha:
      - On #140: the module map, and that the `conn.rs` half landed with plan 17. Close it if `Fixes` did not.
      - On #9: the spike client cleanup gap is closed (test name). The grandchild kill test stays, and why.
        `target.rs` is now split; `measure.rs` is not.
      - On #8: `Running::shutdown` (`target.rs:857`) is now `Children::kill_all` in
        `tools/jetty-latency-probe/src/target/process.rs`.
- [ ] Report: the ledger, the counts, and Review Focus item 5's owner checks, marked NOT MEASURED.

## Ledger of rulings

Executed 2026-12-12 on `plan/probe-split`. The base was 273ed58d; after the rebase it is 7610603b.

**Task 0.**
- `scripts/check.sh` at 273ed58d was green: cargo Passed 4989, Failed 0 (30 ignored); script tests Passed 186, Failed 0.
- `cargo test -p jetty-latency-probe --lib`: Passed 131, Failed 0.
- `git log e2722e68..main` over the probe and its two scripts printed nothing.
- The anchors, the external users and the two script greps matched the plan.

**Close (after the rebase onto 7610603b).**
- `scripts/check.sh` is green: cargo Passed 5027, Failed 0 (30 ignored); script tests Passed 186, Failed 0.
- The probe lib has Passed 144 and `target::` Passed 45, both with Failed 0. The `#[test]` counts sum to 45.
- `Running` has two fields, and the old-field grep prints nothing.
- The untouched-files diff is empty.
- Non-test lines per file: `target.rs` 277, `jetty.rs` 317, `process.rs` 187, `error.rs` 139, `alacritty.rs` 121, `spike.rs` 95, `command.rs` 24.
- `main` gained no commits under `tools/jetty-latency-probe` or the two scripts since the base.

**Rulings.** Each gives the deviation, the reason, and the cost if wrong.

1. **`running_drop_kills_and_reaps_children` gets `trace: None` in Task 5**, though Task 5 does not list it. The constraints allow the `Running` constructor change Task 5 names. Cost: none; the assertions are unchanged.
2. **Test helpers the plan does not name move with their tests** (`env_value`, the spike launch helpers), or go to `test_support.rs` when two modules use them. Cost: a helper sits in a different file.
3. **`start_sends_stderr_…` reads `${CARGO_MANIFEST_DIR:+inherited}`, not `${PATH:+path}`.** `sh` sets a default `PATH`, so the old half passed even under `env_clear()`. The new half fails under `env_clear()`, as shown. Cost: the test fails if run outside cargo.
4. **The `jetty-server` timeout in Task 4's gate runs (`a_held_command_waits_while_a_program_runs`) was #455.** It is fixed on `main` (1d46eee4) after this branch's base, and this branch does not touch `jetty-server`. The post-rebase gate is green. Cost: none seen.
5. **`Trace.private_root`'s comment was reworded.** The plan kept today's comment, but its reason ("Last, so … after `Drop::drop` has killed the children") is false in `Trace`. The comment now names what orders the cleanup: `Trace::finish` copies, then drops the root, and `Running::shutdown` kills before it finishes. Cost: one doc line.
6. **Task 5's review minors were folded into its fix round.**
   - The `spawn` comment is accurate on the failure path.
   - The `prepare_jetty_root` mode check no longer depends on the umask: `run` is pre-created as 0755.
   - `finishing_a_trace_…` gained a copy-fails half: the result is `CopyLogs`, and the root is still removed.

   The count stays at 45. Cost: a longer test.
7. **One fix wave for the whole-branch review.**
   - `spike.rs`'s tests outweighed its code, so they load from `spike/tests.rs` (§3).
   - The `/proc` scan fails loudly.
   - The fixture scripts end in `:`.
   - A vacuous sentence was dropped from the doc.
   - `target.rs`'s `mod` block comes first.
   - `spike::check` takes `jetty::check`'s early-return form.
   - The test helpers have docs.
   - The pid assert prints the pids.
   - The spike test derives its socket name from `socket_name()`.

   Cost: cosmetic churn.
8. **No direct test of `kill_all`'s client-before-server order.** The plan does not ask for one, the code moved verbatim, and it belongs with #9's lifecycle tests. Cost: an order regression stays unpinned until #9.
9. **The controller added the one blank line the fix wave's re-review found missing** (`style` commit), instead of running a second fix wave. Cost: none.

**Implementer choices in Task 5, accepted by review.**
- `Trace::finish` drops the root explicitly after the copy.
- `jetty::check` keeps the base condition `!server.is_file() || !client.is_file()`.
- The new sample-write test calls `Trace::record` directly.
- The traced half of `samples_are_written_…` now writes an empty `jetty-1.log` into its own temp folder when it drops.

**Owner checks, NOT MEASURED here** (they need a display, the screen-share dialog and uinput):
- `cargo test -p jetty-latency-probe --test live -- --ignored --nocapture`
- `LATENCY_TARGET=jetty REFRESH_HZ=<hz> scripts/perf-latency.sh`
