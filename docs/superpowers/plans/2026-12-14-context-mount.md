# Context Mount Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **Owner's call, flagged (#609):** this plan keys the git back-off **per folder** instead of per repo. It is the
> robust choice (reasons in the decisions table), but it changes what a user sees when one folder of a repo fails:
> only that folder waits; the repo's other folders keep their context and keep running `git`. Task 5 is the whole
> change; if the owner rules "per repo", replace Task 5 with "reset only the failing folder's back-off" (row 6's
> cheaper alternative) and keep the rest of the plan.

**Goal:** A dead mount costs the context host one deadline, not one per path on it (#611), and one folder's answer no
longer clears the back-off another folder of the same repo earned (#609).

**Architecture:** The prober's refusal state (stuck calls, cool-downs, the cap) moves out of `Prober` into a
`ProbeGuard` that the git provider's prober and the host's poll prober share. A call that times out on an absolute
path makes the guard read the mount table through a new `jetty-platform` port (`MountTable`; Linux reads
`/proc/self/mountinfo`), and every later path on the same mount is refused while the call is stuck. The git
runner's back-off key becomes the folder.

**Tech Stack:** Rust 2024, `crossbeam-channel`, std `Mutex`/`Arc`; no new dependency.

**Spec:**
- #611: the prober refuses a stuck path, not its mount, so each distinct path on a dead mount costs its own 1 s
  deadline and thread until 16 are stuck; and a path stuck in one prober is not refused by the other, so a dead
  mount holding K repos can hold the context thread about 3K s per poll plus K s across resolves. Fix: block by
  mount point from `/proc/self/mountinfo`, behind a `jetty-platform` port, and share one stuck set between the
  two probers.
- #609: the back-off is keyed by the repo's common dir once a folder is known; a full answer in folder B of a repo
  resets the back-off folder A's failed `git` run set. Fix options: key per folder, or reset only the probe part.
- History: the probers and back-off as they stand came from the context-host plan
  (`git show 234018d4:docs/superpowers/plans/2026-12-14-context-host.md`) and #606, #610, #608
  (`git log --format='%h %s%n%b' 234018d4..5196d6d7 -- crates/jetty-context`; their rulings are in those messages).
  ADR-0028 "Filesystem probes have a deadline" and "Back-off" (`docs/adr/0028-git-context-and-workspaces.md:56-80`).

**Binding:** `CLAUDE.md`, `docs/rules/core.md`, `docs/engineering/standards.md` (§1.1 OS APIs only in platform and
ports beside their types, §1.3 conformance suites and file size, §1.4 shared state behind one owner type, §3
testing), ADR-0028, ADR-0038.

## Owner decisions taken by this plan

| # | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| 1 | Refusal by path only | A stuck call refuses its **mount** (longest mount point the path lies under, compared by equality, never by prefix, so `/` never swallows other mounts) **while it is stuck**, plus the path rule as today. Every later call on a dead mount is answered at once. | Path only: K paths on a dead mount cost K deadlines (the issue). |
| 2 | Cool-down per path | Cool-down **stays per path**. Once the stuck call returns the mount lives; refusing the whole mount for 5–300 s would turn one slow `HEAD` read on `/` into minutes of missing context for every repo on the root disk. | Per-mount cool-down: a flaky (slow but answering) network mount costs one deadline per cool-down instead of one per path, but one slow local read blanks the whole disk. |
| 3 | Two probers, 16 stuck each (32 threads) | One `ProbeGuard` shared by both probers: one stuck list, one cooling list, **one cap of 16** (16 abandoned threads, not 32). | Per-prober caps on a shared list: more threads for no gain; a dead mount now costs one stuck call. |
| 4 | — | The mount table is read **through the prober** under the key `<mount table>` (a relative key, so no mount), right after a timeout. A read that stalls (a hung `umount` holds the mount namespace lock and stalls `/proc/self/mountinfo`) costs one more deadline once; while it is stuck or cooling, timeouts fall back to the path rule. A table that cannot be read whole is an error, never a partial list: a missing mount would attribute its paths to the parent mount (possibly `/`). | Reading it directly on the host thread: unbounded in exactly the dead-mount case. |
| 5 | — | `jetty-platform` gains a portable trait `MountTable` (callers fake it, ADR-0038's rule for traits) with a portable `NoMountTable`, a Linux `ProcMountTable`, and `mount_table()` **on Linux only**: absent elsewhere, so a port must choose (ADR-0038 "absent, never stubbed"). This deviates from the brief's "stub on other targets": `jetty-context` already builds only on Linux (it uses `ProcessHandle`), so a stub would buy nothing now and would hide the missing port later. `jetty-context` holds no `#[cfg]`. | A stub `mount_table()` off Linux: needs an ADR-0038 exception. |
| 6 | Back-off keyed by common dir once known, else by folder | **Per folder**, always. The back-off answers "may this lookup run `git` again?", and the evidence is the folder's own: a failure in A (a subfolder that is its own slow or dead mount, a folder `git` cannot enter, a `git` that crashes on one path) says nothing about B, and B's answer says nothing about A. Per repo is wrong both ways: A's failure also suspends B's `git` runs, and B's success clears A's. Today's key is also inconsistent: an undiscovered folder uses its own path, so it ignores its repo's back-off. | Per repo, resetting only when the folder that failed answers: keeps one suspension for a repo-wide fault but still suspends healthy folders for one folder's fault. Per folder's cost: a repo-wide `git` fault costs one `git` run (≤ 2 s) per folder per back-off step, bounded by the folders terminals sit in; filesystem faults no longer add to it once #611 refuses the dead mount at once. |
| 7 | — | The sharing is wired explicitly at the composition root: `GitConfig::with_probe_guard` and `HostSpawner::with_probe_guard`, both given one `ProbeGuard::new(jetty_platform::mount_table())` in `apps/server`. Without a guard each keeps a private guard that knows no mounts (today's behaviour), so existing tests keep their meaning. | A thread-local or global guard: no wiring, but a singleton (standards §1.3 forbids) and shared between unrelated tests. |

## Already done (close or trim at landing)

None. Neither issue has a comment, and no commit touched `crates/jetty-context` since 5196d6d7
(`git log --oneline 5196d6d7..main -- crates/jetty-context` is empty at f40bc55b; re-run it in pre-flight).

## Global Constraints

- **Worktree:** `scripts/new-worktree.sh context-mount`, then work in `~/Solutions/jetty-context-mount` (`cd` there or
  use absolute paths). Never the EnterWorktree tool: it stops for a permission prompt.
- **Gate:** `scripts/check.sh` green at the end of every task and before landing, with counts ("Passed: N, Failed:
  0" per crate from the `test result:` lines). It takes up to an hour on this shared machine; between commits inside a
  task, `cargo test -p jetty-context -p jetty-platform`, `cargo clippy -p jetty-context -p jetty-platform
  --all-targets -- -D warnings`, `cargo fmt` and `RUSTDOCFLAGS="-D warnings" cargo doc -p <crate> --no-deps` are
  enough. Task 1 must also pass the gate's Windows and macOS clippy lines (`scripts/check.sh:35-38`).
- **Commits:** Conventional Commits scoped by crate (`feat(jetty-platform): …`, `fix(jetty-context): …`,
  `docs(adr): …`), staged by path, each with `Refs #611` or `Refs #609`.
- **Code rules:** no `unwrap`/`expect` outside tests (a poisoned guard lock is taken with
  `unwrap_or_else(PoisonError::into_inner)`: the state stays consistent because nothing panics while holding it);
  no sleeps as synchronisation in tests (gates, `settle`, `await_returns` and the fake clocks exist for this); the
  guard's lock is never held across a wait for a worker; nothing here runs on a PTY or render thread.
- **Shared files, edited additively:** `crates/jetty-platform/src/lib.rs` (a `mod`, a `pub use` block, a doc bullet,
  one line in `conformance`), `crates/jetty-platform/src/unix.rs` (one `mod` line), `apps/server/src/lib.rs`
  (the `HostSpawner` construction at `:159-162` only), `docs/adr/0038-platform-capabilities.md` (name lists and a
  revision line; x11-hardening may also revise this ADR: on a rebase conflict keep both).
- **Untouched** (other wave-2 plans own them): `git diff main...HEAD -- apps/keeper crates/jetty-protocol
  crates/jetty-server crates/jetty-ui crates/jetty-platform/src/x11 crates/jetty-platform/src/open.rs
  crates/jetty-platform/src/editors.rs crates/jetty-platform/src/editors tools` prints nothing.
- **Test files over ~400 lines get no new tests** (standards §1.3): `src/host/tests.rs` (1253) and
  `tests/fake_git.rs` (711) only get call-site or comment edits; `src/git/tests.rs` (389) only gets its assertions
  flipped. New tests go in new files named in each task.
- **Ledger:** record every deviation, with the reason and the cost if wrong, under "## Ledger of rulings" at the
  end of this file, and report them at the end.

## Review Focus

1. **A stuck call on `/`.** Every path whose mount is `/` is refused while it is stuck; a path on any other mount
   (`/home` as its own mount, a tmpfs) still answers. Pinned in Task 3 (`a_stuck_root_call_leaves_other_mounts_alone`).
2. **The wire left out at the root.** If `apps/server` gives the guard to only one of the two, the issue's
   cross-prober cost returns silently. Task 4 checks it with `grep -c with_probe_guard apps/server/src/lib.rs` (2)
   and its wiring test.
3. **An unreadable, oversized or malformed mount table.** Must mean "no mounts known" (path rule), never a partial
   list. Pinned in Task 1 (parser errors) and Task 3 (`a_table_that_cannot_be_read_falls_back_to_the_path`).
4. **The table read itself stalls.** One extra deadline once, then path-only refusals at once. Pinned in Task 3
   (`a_stuck_table_read_costs_one_deadline_then_falls_back`).
5. **Healthy folders of a repo where one folder fails.** They keep running `git` and keep their context. Pinned in
   Task 5.

---

### Task 0: Pre-flight

- [ ] Verify each claim this plan makes and record differences in the ledger:
  `sed -n 174,247p crates/jetty-context/src/probe.rs` (refusal checks, timeout branch), `grep -n "Prober::"
  crates/jetty-context/src/host.rs crates/jetty-context/src/git.rs` (one constructor each), `sed -n '240,250p;430,445p'
  crates/jetty-context/src/git.rs` (the back-off keys), `sed -n 155,165p apps/server/src/lib.rs`, `wc -l` of the test
  files named above, and `git log --oneline 5196d6d7..main -- crates/jetty-context crates/jetty-platform/src/lib.rs`.
- [ ] Baseline counts: `cargo test -p jetty-context -p jetty-platform 2>&1 | grep 'test result'`; write them in the
  ledger.

### Task 1: The mount table port (`jetty-platform`)

**Files:** Create `crates/jetty-platform/src/mounts.rs` (portable: the trait, `NoMountTable`, the conformance
suite) and `crates/jetty-platform/src/unix/mounts.rs` (Linux: `ProcMountTable`, `mount_table`, the parser and its
tests). Modify `crates/jetty-platform/src/lib.rs`, `crates/jetty-platform/src/unix.rs`,
`docs/adr/0038-platform-capabilities.md`.

**Interfaces (Produces):**
- `pub trait MountTable: Send + Sync { fn mount_points(&self) -> Result<Vec<String>, PlatformError>; }` Contract
  (rustdoc): the mount points the calling process sees, absolute, UTF-8, any order, duplicates allowed (stacked
  mounts); `Err` when the table cannot be read whole, never a partial list; may block like a `/proc` read, so a
  caller that must not stall bounds it; any thread.
- `pub struct NoMountTable;` answers `Ok(vec![])` (portable, like `NoKeyTap`).
- Linux only: `pub struct ProcMountTable` with `new()` (`/proc/self/mountinfo`) and `at(path: PathBuf)` (a
  fixture file); `pub fn mount_table() -> Arc<dyn MountTable>` returning `ProcMountTable::new()`;
  `pub const MAX_MOUNT_TABLE_BYTES: u64 = 4 * 1024 * 1024`.
- `conformance::mount_table_conformance(table: &dyn MountTable)`: on `Ok`, every point starts with `/`, contains no
  NUL or newline, and has no trailing `/` except `/` itself.

**Parsing rules (fixed here):** the mount point is the fifth space-separated field of each line; the kernel escapes
space, tab, newline and backslash as `\040`, `\011`, `\012`, `\134`, so `\` followed by three octal digits is one
byte. A line with fewer than five fields, or a `\` not followed by three octal digits, makes the whole read an
`Err` (`PlatformError::Io` with `io::ErrorKind::InvalidData`, context "reading the mount table"). A point whose
bytes are not UTF-8 is skipped: every path the context host probes is a `String`, so none can lie under it. More
than `MAX_MOUNT_TABLE_BYTES` is an `Err` (read with `take(MAX + 1)`), never a cut.

- [ ] **Write the failing tests** in `unix/mounts.rs`'s test module, on fixture text (a tempfile for `at`):
  `parses_the_fifth_field_of_each_line` (two real-shaped lines, e.g. `36 35 98:0 /mnt1 /mnt/parent rw,noatime
  master:1 - ext3 /dev/root rw,errors=continue`); `unescapes_space_tab_newline_and_backslash` (`/mnt/a\040b\011c` →
  `"/mnt/a b\tc"`, `/x\134y` → `"/x\\y"`); `a_short_line_is_an_error_not_a_skip`; `a_bad_escape_is_an_error`
  (`\04`, `\09x`, a trailing `\`); `a_non_utf8_point_is_skipped_and_the_rest_kept` (`\377`);
  `an_oversized_table_is_an_error` (MAX + 1 bytes of valid lines); `the_live_table_holds_root` (`ProcMountTable::new()`
  contains `"/"` and passes `mount_table_conformance`); `no_mount_table_passes_conformance`.
- [ ] Run `cargo test -p jetty-platform mounts`: FAIL (the names do not exist yet).
- [ ] Implement; re-run: all pass. Then show one test failing against a named break: make the parser skip short
  lines instead of erroring → `a_short_line_is_an_error_not_a_skip` fails; restore.
- [ ] `lib.rs`: `mod mounts;`, `pub use mounts::{MountTable, NoMountTable};` on every target, the Linux names under
  `#[cfg(all(unix, target_os = "linux"))]` like `ProcFs`, a doc bullet ("The mount table (`mounts.rs`, the trait;
  `unix/mounts.rs`, Linux): …"), and the `conformance` re-export.
- [ ] ADR-0038: add `MountTable`, `NoMountTable` to the trait bullet ("a caller fakes it") and to "On Windows the
  root holds the portable names only"; add to "What a port must supply": "The mount table: `mount_table` (a port
  with none returns `NoMountTable`; the context host then refuses per path only)". Add a revision line in the ADR's
  convention.
- [ ] Gate for this crate, including the Windows and macOS clippy lines of `scripts/check.sh`; commit
  `feat(jetty-platform): a mount table port, read from /proc/self/mountinfo on Linux` with `Refs #611`.

### Task 2: One refusal state for every prober (`jetty-context`, no mounts yet)

**Files:** Create `crates/jetty-context/src/probe/guard.rs` and `crates/jetty-context/src/probe/guard/tests.rs`.
Modify `crates/jetty-context/src/probe.rs`, `crates/jetty-context/src/lib.rs`.

**Interfaces (Produces):**
- `pub struct ProbeGuard` (`Clone`, `Debug`; re-exported from `lib.rs`): one owner type (§1.4) over an
  `Arc<Mutex<…>>` holding the stuck list (`Stuck`, moved from `probe.rs`), the cooling list, `told_full`, the clock,
  the mount table and its last snapshot. `pub fn new(mounts: Arc<dyn MountTable>) -> Self` (real clock);
  `pub(crate) fn with_clock(mounts, now: Arc<dyn Fn() -> Instant + Send + Sync>) -> Self`.
- `Prober::with_guard(timeout: Duration, guard: ProbeGuard) -> Self`. `Prober::new` and `Prober::with_clock` keep
  their signatures and build a private guard over `NoMountTable`. The test API (`stall_under`, `settle`,
  `await_returns`, `set_timeout`, `advance_clock`, `cooling`, `stuck`) keeps its names; `advance_clock`, `cooling`
  and `stuck` now act on the guard.
- Unchanged: `ProbeError`, the constants, `is_under`, and every refusal and cool-down rule. `MAX_STUCK_PROBES` and
  `MAX_COOLING` now bound the guard, whichever prober added the entry.

`probe.rs` keeps the worker, the deadline and the gates; `guard.rs` decides refusals. Choose the guard's methods
yourself (for example a check before a call, a record of an answer in time, a record of an abandoned call); none
may hold the lock while a worker is awaited.

- [ ] **Move first, behaviour unchanged:** extract the state; `cargo test -p jetty-context`: the same count as the
  baseline, all passing. Commit `refactor(jetty-context): the prober's refusal state moves to a ProbeGuard`
  (`Refs #611`).
- [ ] **Write the failing tests** in `probe/guard/tests.rs`, two `Prober::with_guard` over one
  `ProbeGuard::with_clock(Arc::new(NoMountTable), …)`; reuse `stuck_on`, `reporting`, `nothing_ran`, `settle_to`
  and `clocked` from `probe/tests.rs:17-52,126-160` by moving them into a `#[cfg(test)] pub(crate) mod
  test_support` in `probe.rs` that both test files use (do not copy them):
  - `a_path_stuck_in_one_prober_is_refused_by_the_other`: stall `/m/a` in A; B's probe on `/m/a/HEAD` is
    `Blocked("/m/a")` and its closure never runs; B's probe on `/m/b` answers.
  - `a_cool_down_set_in_one_prober_holds_in_the_other`: stall and release `/m/a` in A and wait for its return
    (`await_returns`); then B on `/m/a` is `Cooling`; an answer in time in B at `/m/a` ends it for A too.
  - `the_stuck_cap_counts_both_probers`: 8 stalls in each (`QUICK_STALL`), then both refuse `Full(16)`, and one
    release in A frees a call in B.
  - `dropping_one_prober_keeps_its_stuck_calls_refused`: A stalls `/m/a` and is dropped; B still refuses it.
- [ ] Run them: they pass only with sharing. Named break: give `Prober::with_guard` a fresh guard instead of the
  given one → all four fail. Restore.
- [ ] Commit `fix(jetty-context): the probers can share one stuck list, cool-downs and cap` (`Refs #611`).

### Task 3: A stuck call refuses its mount (`jetty-context`)

**Files:** Modify `crates/jetty-context/src/probe/guard.rs`, `crates/jetty-context/src/probe.rs`; tests in
`crates/jetty-context/src/probe/guard/tests.rs` (split into `guard/tests.rs` + `guard/mount_tests.rs` if it nears
400 lines).

**Interfaces:** Consumes `MountTable` (Task 1), `ProbeGuard` (Task 2). Produces `pub(crate) const
MOUNT_TABLE_KEY: &str = "<mount table>"`; `ProbeError::Blocked(String)` now names the stuck path (path rule) or
the mount point (mount rule).

**Rules (fixed here):**
- When a call on an **absolute** path times out (the table's own key is relative, so its timeout never reads the table), the prober records it as today, then
  reads the guard's table through `run(MOUNT_TABLE_KEY, …)` (same deadline, same refusals, a fresh worker). On
  `Ok(Ok(points))` the snapshot is replaced and the stuck entry takes `mount = the longest point the path is
  under` (by `is_under`); on anything else it keeps `mount = None`.
- A probe on `path` is `Blocked` when it is under a stuck entry's path (today), **or** when that entry has a mount
  and the longest point of the current snapshot that `path` is under **equals** it. A relative path has no mount.
- Cool-downs, answers in time and the cap are unchanged (decisions 2 and 3).

- [ ] **Write the failing tests**, each with a fake `MountTable` (a `Vec<String>`, or one that answers `Err`)
  whose points are tempdir-free strings such as `/`, `/m`, `/mx`, `/m/inner`:
  - `a_stuck_call_refuses_every_path_on_its_mount`: stall `/m/a/HEAD`; `/m/b/HEAD` is `Blocked("/m")` and never
    runs; the guard holds 1 stuck call, not 2.
  - `a_sibling_with_a_shared_prefix_is_another_mount`: `/mx/a` answers.
  - `a_nested_mount_is_not_refused`: `/m/inner/a` answers (its mount is `/m/inner`).
  - `a_stuck_root_call_leaves_other_mounts_alone`: stall `/r/HEAD` (mount `/`); `/s/HEAD` is `Blocked("/")`, `/m/a`
    answers.
  - `a_relative_key_never_takes_a_mount`: stall `git`; `/m/a` answers; `git` is still `Blocked("git")`.
  - `the_mount_is_free_once_the_call_returns`: release the stall and settle; `/m/b` answers at once, `/m/a/HEAD`
    is `Cooling` (per path).
  - `a_table_that_cannot_be_read_falls_back_to_the_path`: table answers `Err`; after the stall `/m/b` answers.
  - `a_stuck_table_read_costs_one_deadline_then_falls_back`: `stall_under(MOUNT_TABLE_KEY)`; the first timeout
    costs two deadlines (2 stuck calls); a second timeout on `/n/x` refuses the table read at once (still 3 stuck,
    not 4), and `/n/y` answers.
- [ ] Run: FAIL. Implement; run: PASS. Named breaks, one run each: compare mounts by `is_under` instead of equality
  → `a_stuck_root_call_leaves_other_mounts_alone` and `a_nested_mount_is_not_refused` fail; read the table directly
  instead of through `run` → `a_stuck_table_read_costs_one_deadline_then_falls_back` counts 1 stuck call, not 2.
  Restore.
- [ ] Module docs: `probe.rs`'s header says what is refused (the path, and its mount while the call is stuck) and
  why the table is read through the prober.
- [ ] Gate; commit `fix(jetty-context): a stuck filesystem call refuses its whole mount` (`Refs #611`).

### Task 4: Wire one guard through the host and the git provider

**Files:** Modify `crates/jetty-context/src/git.rs` (`GitConfig`, its `Debug` at `:120-131`, `with_config` at
`:196-204`), `crates/jetty-context/src/host.rs` (`HostSpawner`, `Host` at `:289`, the `ContextHost` rustdoc at
`:178-192`), `apps/server/src/lib.rs:159-162`, `docs/adr/0028-git-context-and-workspaces.md`. Create
`crates/jetty-context/src/host/guard_tests.rs` (declared `#[cfg(test)] mod guard_tests;` beside `mod tests;`).
Edit call sites only in `src/host/tests.rs` and `tests/fake_git.rs` if a signature forces it.

**Interfaces (Produces):**
- `GitConfig { pub probe_guard: Option<ProbeGuard>, … }`, `None` from `from_env()`;
  `pub fn with_probe_guard(self, guard: ProbeGuard) -> Self`. `with_config` uses `Prober::with_guard` when `Some`
  (cool-downs then run on the guard's clock), else `Prober::with_clock(cfg.probe_timeout, cfg.now)` as today.
- `HostSpawner::with_probe_guard(self, guard: ProbeGuard) -> Self`; `HostSpawner::new` and `Host::new` keep their
  signatures (a private guard over `NoMountTable`), and the spawner hands its guard to the host it starts.
- `apps/server`: `let guard = ProbeGuard::new(jetty_platform::mount_table());` passed to both.

- [ ] **Write the failing test** in `host/guard_tests.rs`:
  `a_folder_stuck_in_the_git_provider_is_refused_by_the_poll`. State: one `ProbeGuard::with_clock(Arc::new(
  NoMountTable), …)`; a `GitProvider` whose config has that guard, `probe_timeout` of 250 ms and a missing program
  (as `stuck_provider`, `src/git/tests.rs:22-29`); a `Host` built as in `a_stuck_watch_file_is_skipped_and_others_still_change`
  (`src/host/tests.rs:1029`) and given the guard. Stall the folder with `stall_probes_under(d)` and `resolve(d)`
  (`Err`); then the host's prober on `<d>/.git/HEAD` is `Blocked(d)` without a new stuck call (guard: 1 stuck).
  Second test, `the_spawner_gives_its_guard_to_its_host`: factor the `Host` construction out of
  `HostSpawner::start` into one function both use (it takes the spawner's providers, config and guard, and the
  sink), build a host through it from `HostSpawner::new(..).with_probe_guard(guard)`, and assert as above.
- [ ] Run: FAIL. Implement; PASS. Named break: drop the guard hand-off in that function → the second test fails.
- [ ] `apps/server`: wire it; `grep -c with_probe_guard apps/server/src/lib.rs` prints 2.
- [ ] Docs: the `ContextHost` rustdoc's thread count (one shared cap: up to 16 abandoned probe threads, 16 reaper
  threads, plus the uncounted spawn reaps; a stuck call refuses its mount). ADR-0028 "Filesystem probes have a
  deadline" (`:56-67`): replace "At most 16 calls may be stuck in each prober" through "is not refused by the
  other." with the shared guard and the mount rule; add a `## Revisions` entry for #611 quoting the replaced text,
  with the why; add to Alternatives considered "Cool down the whole mount" and "Read the mount table on the host
  thread" with their costs (decisions 2 and 4).
- [ ] Gate; commit `fix(jetty-context): the host and the git provider share one probe guard` (`Refs #611`). The
  `apps/server` line may ride in this commit: it is wiring only.

### Task 5: The git back-off is kept per folder (#609)

**Files:** Modify `crates/jetty-context/src/git.rs` (the key at `:244-248`; `resolve` at `:434-443` passes
`cwd`, not `&d.common_dir`, to `branch`, `probe` and `succeeded`), `crates/jetty-context/src/git/runner.rs:135-137`
(the key doc: "the folder"), the assertions of `src/git/tests.rs:118-148` and `:203-230` (they pin the common dir
as the key: flip them to the folder, and say why in the assertion text), the `moody_git` comment at
`tests/fake_git.rs:285-290`, and ADR-0028 "Back-off" (`:77-80`) plus a `## Revisions` entry for #609. Create
`crates/jetty-context/tests/backoff.rs` (uses `tests/common/mod.rs`: `install_script`, `FakeClock`, `config`,
`line_count`, `canon`).

**State the tests need:** one fake common dir `C` with two worktrees: folder A, a linked worktree whose git dir
`C/worktrees/a` holds the reftable placeholder `HEAD` (`ref: refs/heads/.invalid\n`, so every resolve of A runs
`git rev-parse --abbrev-ref HEAD`), and folder B, the main worktree, whose git dir `C` holds `ref: refs/heads/main`
(a cache hit needs no `git`). A fake `git` (as `reftable_fallback_uses_abbrev_ref`, `tests/fake_git.rs:432`) that
prints each folder's five-line discovery by its `-C` argument, counts its runs, and for `--abbrev-ref` reads that
folder's mode file (`mode-a`, `mode-b`): `ok` (or no file) prints `topic`, `crash` runs `kill -SEGV $$`.

- [ ] **Write the failing tests** in `tests/backoff.rs`:
  - `a_full_answer_in_one_folder_keeps_another_folders_back_off`: at 0 ms resolve A (`ok`) and B; set `crash`;
    A at 0 is unknown 5 000 ms; B at 1 ms gives its context with no `git` run; A at 2 ms is unknown 4 998 ms with
    **no** `git` run; A at 5 000 ms runs and is unknown **10 000** ms (doubled: B did not reset it).
  - `one_folders_failure_does_not_suspend_git_in_another`: the same repo, but B's `HEAD` is the placeholder too and
    the fake fails only for A; after A fails at 0, B at 1 ms runs `git` and gives `Branch::Named("topic")`.
  - `a_folders_answer_resets_only_its_own_back_off`: both placeholder `HEAD`s, both `crash`: A at 0 and B at 1 ms
    are each unknown 5 000 ms; set `mode-a` to `ok`; A at 5 000 ms answers; B at 5 001 ms runs and is unknown
    10 000 ms (its own run of failures, not reset by A's answer).
- [ ] Run `cargo test -p jetty-context --test backoff`: FAIL (today's key is the common dir). Implement; PASS. Named
  break: restore the common-dir key in `discover` only → the first test fails at the 2 ms step.
- [ ] Run the whole crate: the flipped unit assertions pass, nothing else changed.
- [ ] Gate; commit `fix(jetty-context): the git back-off is kept per folder` (`Refs #609`).

### Task 6: Closing

- [ ] **Follow-ups.** Do the closely related ones the work turns up (same files, no owner ruling, about half a day
  or less), and land them with this work. Candidates to check: the `ProbeError::Blocked` log lines name the mount
  when the mount rule refused; `MAX_BACKOFF_KEYS` (256) is still the right bound with per-folder keys (the host
  tracks at most the folders terminals sit in; say so in its doc). Defer, as a filed issue with a recommendation:
  splitting `src/host/tests.rs` (1253 lines) and `tests/fake_git.rs` (711) by responsibility; a per-mount
  cool-down for flaky network mounts if the owner wants it (decision 2); anything touching another wave-2 plan's
  files.
- [ ] **Rebase** onto `main`; `git log --oneline ORIG_HEAD..main -- crates/jetty-context crates/jetty-platform
  apps/server/src/lib.rs docs/adr/0028-git-context-and-workspaces.md docs/adr/0038-platform-capabilities.md` names
  any plan that touched the same files; re-read its changes against ours.
- [ ] **Gate:** `scripts/check.sh` green after the rebase, with counts.
- [ ] **Land:** `scripts/land.sh` from the worktree; quote `land: LANDED <sha> on main`.
- [ ] **Issues:** `gh issue close 611 --comment "Landed in <sha>: a stuck call refuses its mount, and the git
  provider and the host share one probe guard."` and `gh issue close 609 --comment "Landed in <sha>: the git
  back-off is kept per folder."` (or a partial comment naming what is left).
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md` "Retiring": the rules already live in
  ADR-0028, ADR-0038 and the module docs; each ledger ruling that changes behaviour goes into ADR-0028 or the module
  doc; every deferred item has an issue; `git grep -n 2026-12-14-context-mount` is empty; delete the file; land.
- [ ] **Clean up:** remove the worktree and the `plan/context-mount` branch.

## Ledger of rulings

Format: `Ruling: <what> — <why> — cost if wrong: <cost>`.

- Ruling: the per-task gate was the two crates' test, clippy, fmt and doc (plus Task 1's Windows and macOS clippy lines); the full `scripts/check.sh` ran after the last task, after the rebase — the plan's own between-commit list; the full gate takes up to an hour here — cost if wrong: a cross-crate break found at the end (apps/server is the only other crate touched).
- Ruling: `mount_table_conformance` drops the "no newline" rule; the parser makes a decoded NUL or a non-absolute point an `InvalidData` error — a newline is a legal Linux path byte the parser decodes from `\012`, so the plan's parser and suite contradicted each other — cost if wrong: none (such a mount point is kept, correctly).
- Ruling: the stuck cap cannot overshoot — both probers run on the one `jetty-context` thread, so a call's admit and abandon finish before the next starts (stated on the guard's state) — cost if wrong: a future cross-thread share could abandon one or two threads past 16.
- Ruling: probers built without a shared guard use `ProbeGuard::without_mounts` (reads no table), not a guard over `NoMountTable` — reading an always-empty table costs a worker per timeout and could itself time out in the 5 ms tests — cost if wrong: none observable.
- Ruling: a failed mount-table read keeps the last snapshot; the new stuck call takes no mount — a transient failure should not drop refusals other stuck calls earned — cost if wrong: a stale snapshot, only while that mount's own call is stuck.
- Ruling: `Host::new` and `Prober::new` are `#[cfg(test)]` — the library no longer calls them and `-D warnings` rejects dead code; signatures kept — cost if wrong: one attribute to remove.
- Ruling: Task 5's named break (the common-dir key in `discover` only) did not fail test 1, whose steps are all cache hits; a fourth test, `one_folders_failed_discovery_does_not_suspend_another_folders_discovery`, forces misses and fails under it — cost if wrong: none.
- Ruling (final review C1): only a canonical path's stuck call takes a mount (`PathKind::Canonical`: git dirs as `git rev-parse --path-format=absolute` prints them, verified on git 2.56.1 through symlinks, and files under them); the folder checks, the discovery and cache walks and the `git` spawn refuse only their paths — the shell's folder is the logical `$PWD`, so comparing strings credited a stall through `~/nfs -> /mnt/nfs` to `/home` or `/`; canonicalising it would itself hang — cost if wrong: a dead mount reached only through a symlinked folder costs one deadline per folder (#651).
- Ruling: `ContextProvider::watch` promises files in a canonical folder (`jetty-core/src/ports.rs`, rustdoc only) — the poll's mount rule relies on it — cost if wrong: a future provider returning logical paths would credit a stall to the wrong mount.
- Ruling: a mount-rule refusal is its own `ProbeError::MountBlocked` — "a call on / is stuck" misled a log reader — cost if wrong: none.
- Ruling: the branch's `key` parameters (`branch`, `ask_branch`, `ask_short_id`, `runner.run`, `cache_hit`) are dropped — with the back-off per folder each always equalled the folder — cost if wrong: none (behaviour identical, tests unchanged).
- Ruling: the real-git test helper pins `init.defaultRefFormat=files` — a global reftable default made the watch tests see `tables.list` — cost if wrong: none.
- Deferred, filed: #649 (split the two oversized jetty-context test files), #650 (per-mount cool-down for flaky network mounts, owner ruling), #651 (probe the shell's canonical folder from `/proc/<pid>/cwd`, new design). The gate's one failure, jetty-ui's `a_silent_upgrade_leaves_the_overlay_after_its_bound` under load, is #583 (commented).
