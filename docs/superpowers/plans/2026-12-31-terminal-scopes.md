# A systemd scope per terminal — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A memory kill in one terminal leaves the server, the keeper and every other terminal running (#798).

**Architecture:** `witty-dbus` learns the systemd calls. `witty-platform` gets a `ProcessScopes` port, a spawn that
holds the child before `exec` until it is placed, and the systemd implementation. `apps/server` composes it for
terminals and for the keeper.

**Tech Stack:** Rust, `rustix`, `nix::libc`, `crossbeam-channel`, `witty-dbus`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-31-terminal-scopes-design.md`

## Global Constraints

- Placement limit 500 ms; the child releases itself after 1 s; no attempt for 30 s after an unreachable or silent bus.
- Any placement failure starts the program unplaced. It never fails a terminal start.
- Scope names: `witty-terminal-<terminal id>-<nonce>.scope`, `witty-server-<nonce>.scope`.
- Properties: `PIDs`, `Description`, `CollectMode=inactive-or-failed`, `TimeoutStopUSec=10000000`,
  `OOMPolicy=continue`, `PartOf` copied from the caller's unit (left out when empty).
- Bus: `$XDG_RUNTIME_DIR/bus` only. Never read `DBUS_SESSION_BUS_ADDRESS`.
- Witty never stops a scope.
- `cargo tree -p witty-server -e all | grep -c witty-dbus` and the same for `witty-keeper-app` print 0.
- Between `fork` and `exec`: raw system calls on stack storage only. `unsafe` only in `witty-platform`, with `SAFETY`.
- Never test against the owner's running Witty. Every test unit has a random name, and the test stops only its own.
- Public commit identity, Conventional Commits, no co-author trailers.

## Review Focus

1. The bus accepts the connection and never answers: the terminal opens within the limit, and the next opens at once.
   (Task 3)
2. The program forks the moment it runs: its child is in the scope too. (Task 5)
3. A program that left the terminal's session (`setsid`) still runs after its terminal closes. (Task 5)
4. systemd older than 253 refuses `OOMPolicy`: the terminal still gets its scope. (Task 2)
5. A start cancelled while its child is held: no program runs, and the worker returns. (Task 4)

---

### Task 1: The end-to-end test, failing on today's build

**Files:**
- Create: `apps/server/tests/memory_kill.rs`
- Modify: `apps/server/tests/support/keeper.rs` (a start inside a unit), `scripts/check-ignored.sh` (set `systemd`),
  `docs/engineering/standards.md` (§3, the ignored tests list)

**Interfaces:**
- Produces: `support::keeper::start_in_unit(tmp: &Path, runtime: &Path, props: &[&str]) -> (Started, Stream, TestUnit)`,
  each of `props` one more `-p` for the unit. `TestUnit`
  stops its unit, and each scope the test's processes were in, when dropped.
- Produces: `unit_of(pid: u32) -> String`, the last component of the `0::` line of `/proc/<pid>/cgroup`.

- [ ] **Step 1: Write `start_in_unit`.** It runs the starter under `systemd-run --user --collect
  --unit=witty-test-<nonce> -p OOMPolicy=stop -p ExitType=cgroup`, passing the sandbox environment of
  `server_command` with `--setenv`. `systemd-run` itself keeps the real `XDG_RUNTIME_DIR`. It links
  `<runtime>/bus` to the real `$XDG_RUNTIME_DIR/bus` first, then finds the keeper and the server as `start_with` does.

- [ ] **Step 2: Write the test,** `#[ignore = "needs a systemd user manager with the memory controller"]`; it fails,
  naming what is missing, when run without one.

```rust
#[test]
fn a_memory_kill_in_one_terminal_leaves_the_server_and_the_others_running() {
    // Two terminals; shell_a and shell_b come from `shell_of`.
    // `unit_of(shell_a)` is limited, whichever unit that is, so the test means the same on every build:
    //   systemctl --user set-property --runtime <unit> MemoryMax=256M MemorySwapMax=0
    // Terminal A runs a program that stops by itself at 512 MiB if nothing kills it:
    //   head -c 512M /dev/zero | tail > /dev/null; echo "ended-$?"
    // `tail` was killed: A's screen shows "ended-137".
    assert!(!started.server.has_exited(), "the server ended");
    assert!(!started.keeper.has_exited(), "the keeper ended");
    assert!(!shell_b.has_exited(), "the other terminal ended");
    assert!(!shell_a.has_exited(), "the shell that ran the program ended");
    // Terminal B answers `echo alive-$((1+1))` with "alive-2".
}
```

- [ ] **Step 3: Add the `systemd` set** to `scripts/check-ignored.sh`: usage text, the argument list, a check for
  `systemd-run` like the one for `dbus-daemon`, a build of `witty-keeper-app`, then the test with `--ignored
  --test-threads=1`. It is not in the default sets.
- [ ] **Step 4: Run `scripts/check-ignored.sh systemd`.** Expected: `systemd: Passed: 0, Failed: 1`, with "the server
  ended" or a closed connection. Confirm with `journalctl --user -u <unit>` that the result was `oom-kill`. Keep the
  output for the final report.
- [ ] **Step 5: Commit** `test(witty-server-app): show that one memory kill ends every terminal (#798)`.

### Task 2: systemd's calls in `witty-dbus`

**Files:**
- Create: `crates/witty-dbus/src/systemd.rs`, `crates/witty-dbus/src/systemd/tests.rs`
- Modify: `crates/witty-dbus/src/lib.rs` (exports and the module doc's list of users)

**Interfaces:**
- Produces, all `#[cfg(unix)]`:

```rust
pub struct ScopeRequest<'a> { pub name: &'a str, pub description: &'a str, pub pid: u32, pub part_of: &'a [String] }
/// Asks for the scope. The reply does not mean the process has moved.
pub fn start_scope(c: &Connection, r: &ScopeRequest<'_>, timeout: Duration) -> Result<(), DbusError>;
/// `PartOf` of the unit `pid` runs in.
pub fn unit_part_of(c: &Connection, pid: u32, timeout: Duration) -> Result<Vec<String>, DbusError>;
/// The pid the bus sees for this connection (`GetConnectionUnixProcessID` of its unique name).
pub fn pid_on_bus(c: &Connection, timeout: Duration) -> Result<u32, DbusError>;
```

- [ ] **Step 1: Write failing tests** on `FakeBus` with a peer named `org.freedesktop.systemd1`, following
  `settings/tests.rs`:
  - `a_scope_is_asked_for_with_its_properties`: `StartTransientUnit`, signature `ssa(sv)a(sa(sv))`, mode `fail`, the
    exact properties in Global Constraints, and an empty last array.
  - `an_empty_part_of_is_left_out`.
  - `a_refused_policy_is_tried_once_without_it`: the peer answers an error whenever `OOMPolicy` is present; two calls,
    `Ok`.
  - `a_second_refusal_is_the_error`: exactly two calls, `DbusError::Remote`.
  - `both_tries_share_one_timeout`: the first call is refused late, the second never answered; it returns
    `DbusError::Timeout` within the one timeout plus test slack.
  - `part_of_is_read_from_the_units_object`: `GetUnitByPID`, then `Properties.Get` on the path it returned.
  - `pid_on_bus_is_the_buss_answer`. The fake bus learns `GetConnectionUnixProcessID` (`testing/methods.rs`) and
    answers this process's pid; a setter overrides it.
- [ ] **Step 2: Run** `cargo test -p witty-dbus systemd`. Expected: does not compile.
- [ ] **Step 3: Implement** through `Proxy`, with systemd's names as constants in this file only. Retry after any
  `DbusError::Remote`; the error names differ between systemd versions.
- [ ] **Step 4: Run it again.** Expected: 7 passed. Then `cargo test -p witty-dbus`: no failures.
- [ ] **Step 5: Commit** `feat(witty-dbus): ask systemd for a scope`.

### Task 3: The port, the held spawn and the systemd scopes in `witty-platform`

**Files:**
- Create: `crates/witty-platform/src/unix/scope.rs` (port and held spawn), `crates/witty-platform/src/unix/scope/systemd.rs`
  and `crates/witty-platform/src/unix/scope/tests.rs`
- Modify: `crates/witty-platform/src/unix.rs`, `src/lib.rs`, `Cargo.toml` (feature
  `systemd-scopes = ["dep:witty-dbus"]`), `src/unix/procfs.rs` (`ProcFs::cgroup`)

**Interfaces:**
- Consumes: Task 2's functions.
- Produces, Linux only:

```rust
pub const PLACE_LIMIT: Duration = Duration::from_millis(500);
pub enum ScopeLabel { Terminal(TerminalId), Server }
/// Puts a process in a group of its own. `Ok` once it has moved; must return by `deadline`.
pub trait ProcessScopes: Send + Sync {
    fn place(&self, pid: u32, label: ScopeLabel, deadline: Instant) -> Result<(), ScopeError>;
}
/// `cmd.spawn()`, with the child held before `exec` until `scopes` has placed it, failed, or run out of time.
/// A readable `cancelled` ends the held child: the error is `ECANCELED`.
pub fn spawn_placed(cmd: &mut Command, scopes: &dyn ProcessScopes, label: ScopeLabel,
    cancelled: Option<Arc<OwnedFd>>) -> io::Result<Child>;
impl ProcFs { pub fn cgroup(&self, pid: u32) -> Option<String> } // the path of the `0::` line
/// Feature `systemd-scopes`. `None` where scopes are not used (spec, "When scopes are used").
impl SystemdScopes { pub fn for_this_process() -> Option<Self> }
```

  `ScopeError` is a `thiserror` enum: `NoBus`, `Refused`, `TimedOut`, `Paused` (inside the 30 s), `ForeignPids`.

How the hold works, since `Command::spawn` blocks its caller until `exec`: the caller adds a `pre_exec` hook after any
already on `cmd`, then calls `spawn` with a second thread (`std::thread::scope`) waiting on an eventfd. The hook writes
its own pid to that eventfd and polls a release eventfd and `cancelled` for 1 s. The thread places the pid and always
writes the release, by a drop guard. `spawn` returning first (a failed `chdir` never reaches the hook) wakes the
thread. If the thread cannot be started, spawn without the hook.

- [ ] **Step 1: Write failing tests for the held spawn** with a fake `ProcessScopes`:
  - `the_program_does_not_run_before_it_is_placed`: the fake checks that the program's marker file does not exist.
  - `a_failed_placement_still_runs_the_program`.
  - `a_placement_that_panics_still_runs_the_program`.
  - `a_missing_program_is_still_not_found` (`ErrorKind::NotFound`) and `a_missing_folder_fails_without_placing`.
  - `a_cancelled_hold_runs_nothing`: `ECANCELED`, and the marker file never appears.
  - `the_child_lets_itself_go`: the fake blocks past 1 s, and the marker appears while it still blocks.
- [ ] **Step 2: Write failing tests for `SystemdScopes`** on a private constructor that takes a connect function, a
  `ProcFs` root and a clock reading:
  - `placed_only_once_the_cgroup_says_so`: the fake systemd replies at once and the cgroup file changes later.
  - `a_silent_bus_costs_one_wait`: the first `place` is `TimedOut` by its deadline; the next is `Paused` at once.
  - `after_30_s_it_tries_again`, and `a_refusal_does_not_pause`.
  - `a_closed_connection_is_opened_again`.
  - `another_pid_namespace_is_refused`: the bus reports another pid; no `StartTransientUnit` is sent.
  - `scopes_are_used_only_below_the_user_manager`: true for
    `/user.slice/user-1000.slice/user@1000.service/app.slice/x.service`; false for
    `/user.slice/user-1000.slice/session-2.scope`, `/`, another uid's manager, and no `0::` line.
  - `two_scopes_of_one_terminal_have_different_names`.
- [ ] **Step 3: Run** `cargo test -p witty-platform --features pty,systemd-scopes scope`. Expected: does not compile.
- [ ] **Step 4: Implement.** `SystemdScopes` owns one thread, `witty-scopes`, holding the connection, because
  `Connection`'s handshake can block for 10 s. `place` sends it a request and waits until `deadline`; the thread skips
  a request whose deadline has passed. It checks `pid_on_bus` and reads `unit_part_of` once per connection. After the
  reply it reads the cgroup every 2 ms until the deadline. Log one `warn` when a pause begins, `debug` for the rest.
- [ ] **Step 5: Run it again.** Expected: 15 passed. Then the crate's cross checks as `scripts/check.sh` runs them.
- [ ] **Step 6: Commit** `feat(witty-platform): start a program in a systemd scope of its own`.

### Task 4: Every terminal in its own scope

**Files:**
- Modify: `crates/witty-pty/src/io.rs`, `crates/witty-pty/src/lib.rs`, `crates/witty-pty/tests/pty.rs`,
  `apps/server/src/main.rs` (where `PtySpawner` is built), `apps/server/Cargo.toml` (feature `systemd-scopes`)

**Interfaces:**
- Consumes: `ProcessScopes`, `ScopeLabel::Terminal`, `spawn_placed`, `SystemdScopes::for_this_process`.
- Produces: `ScopedPtySpawner::new(scopes: Arc<dyn ProcessScopes>)`, a `TerminalSpawner`. `PtySpawner` stays as it is.

- [ ] **Step 1: Write failing tests** in `tests/pty.rs`:
  - `a_scoped_terminal_is_placed_under_its_own_id`: the fake gets `Terminal(id)` and the pid `child_pid` reports.
  - `a_scoped_terminal_whose_placement_fails_still_answers`.
  - `cancelling_a_held_start_ends_it`: cancel while the fake blocks; `spawn` returns an error and nothing ran.
  - `witty_pty::testing::conformance::spawner` passes for `ScopedPtySpawner`.
- [ ] **Step 2: Run** `cargo test -p witty-pty --test pty scoped`. Expected: does not compile.
- [ ] **Step 3: Implement.** `spawn_checked` takes `Option<&dyn ProcessScopes>` and passes `spec.cancelled` on.
  `adopt` is the same for both spawners. `main.rs` uses the scoped one when `for_this_process` gives one, and logs
  which at `info`.
- [ ] **Step 4: Run** `cargo test -p witty-pty -p witty-server-app`. Expected: no failures, and no `witty-*` unit in
  `systemctl --user list-units` that was not there before.
- [ ] **Step 5: Run `scripts/check-ignored.sh systemd`.** Expected: Passed: 1, Failed: 0.
- [ ] **Step 6: Commit** `fix(witty-server-app): keep other terminals running after a memory kill` with `Fixes #798`
  in the body.

### Task 5: The server and the keeper in a scope, and lifetimes on real systemd

**Files:**
- Modify: `apps/server/src/daemon.rs` (`start_plain`), `apps/server/src/daemon/keeper.rs` (`spawn_keeper_at`),
  `apps/server/tests/memory_kill.rs`

**Interfaces:**
- Consumes: `spawn_placed`, `ScopeLabel::Server`, Task 1's `start_in_unit` and `unit_of`.

- [ ] **Step 1: Write failing tests** beside Task 1's, ignored the same way:
  - `the_server_outlives_the_unit_it_was_started_in`: `unit_of` the server and the keeper are equal and start with
    `witty-server-`; after `systemctl --user stop <test unit>` the server and a shell still run.
  - `a_programs_children_are_in_its_terminals_scope`: a terminal whose configured shell is `/bin/sh -c 'sleep 600 &
    exec /bin/sh'`; the `sleep` and the shell share a unit starting with `witty-terminal-`.
  - `a_program_that_left_the_terminal_outlives_it`: run `setsid sleep 600 &`, close the terminal, wait for the shell
    to exit; the `sleep` still runs. The test then ends it by its pidfd.
  - `scopes_end_with_what_the_server_is_part_of`: the scopes' `PartOf` equals the test unit's (pass
    `PartOf=<a target the test names>` in `props`).
- [ ] **Step 2: Run `scripts/check-ignored.sh systemd`.** Expected: the first and last fail on the server's unit.
- [ ] **Step 3: Implement** in both functions, using the plain `spawn` when there are no scopes. A placement counts
  inside `DAEMON_WAIT`, which stays 2 s. `--foreground` run by hand is not placed.
- [ ] **Step 4: Run it again.** Expected: Passed: 5, Failed: 0. Then `cargo test -p witty-server-app -p
  witty-keeper-app`: no failures.
- [ ] **Step 5: Commit** `fix(witty-server-app): start the server outside the first window's unit (#798)`.

### Task 6: Records, the gate and landing

**Files:**
- Create: `docs/adr/NNNN-a-systemd-scope-per-terminal.md` (the next free number when landing)
- Modify: `docs/adr/0021-*.md`, `docs/adr/0038-*.md`, `docs/adr/0047-*.md`, `docs/engineering/standards.md`,
  `docs/user/keep-terminals-running.md`
- Delete: this plan and its spec

- [ ] **Step 1: Write the ADR** from the spec's Approaches and Design, with what the build changed.
- [ ] **Step 2: Revise ADR-0021 and ADR-0047** as `docs/rules/process/docs-and-rules.md` says: the `witty-server`
  crate still links no D-Bus; the server program does, for this one use. Add the new names to ADR-0038's port list.
- [ ] **Step 3: Update the standards:** the §1.1 diagram (`platform` uses `dbus` with `desktop-settings` or
  `systemd-scopes`), and §1.2's sentence on who links `witty-dbus`.
- [ ] **Step 4: Add a row to the user page's table:** "A program is killed for using too much memory, on Linux with
  systemd" | "The others keep running, and so does that terminal's shell" | "Nothing closes". Below it: terminals
  opened before an upgrade to this version get this once reopened.
- [ ] **Step 5: Time a terminal start** with and without scopes, 20 each in the sandbox, and put both medians in the
  ADR. Over 100 ms added at the median: stop and ask the owner.
- [ ] **Step 6: Retire the plan and spec** (`specs-and-plans.md`, "Retiring").
- [ ] **Step 7: Run** the two `cargo tree` checks (0 and 0), `scripts/check-ignored.sh systemd dbus`, then
  `scripts/land.sh`. After `land: LANDED <sha>`, remove the worktree and branch. Report the counts, Task 1's failing
  output and both medians.
