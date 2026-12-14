# Context Host Robustness Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** One dead NFS, sshfs or FUSE folder no longer stops context for every terminal (#281). A new repo inside a
known folder is found (#92). `watch` never names another git dir's `HEAD` (#93). A caught panic is logged with its
message, through one helper in `jetty-core` (#298). The context host's timing items from #98 are fixed, and its tests
move out of `host.rs`.

**Architecture:** All in `crates/jetty-context`, except one new `jetty-core` file and two small call-site swaps.
- A new `Prober` (`src/probe.rs`) runs each filesystem call on a kept worker thread and waits at most a deadline.
  - If the call is stuck at the deadline, the worker is abandoned and replaced, and the call counts as unknown.
  - Later probes on that path, or under it, are refused at once until the stuck call returns.
  - At most 16 abandoned workers per prober. At the cap, every probe is refused until one returns.
  - `GitProvider` owns one prober for `is_dir`, `read_head`, the `.git` walk, `canonicalize` and the reftable checks.
    The host owns another for the watch poll's `metadata`.
  - The host thread then never waits on a filesystem call without a bound.
- #92: a cached folder is used only if no folder between it and the worktree root has a `.git` entry. The walk starts
  from the folder's canonical path, stored when the folder is discovered.
- #93: `resolve` works out the watched files and keeps them with the fact it returns. `watch(fact)` answers only for
  that fact. The `git_dirs` map goes.
- #298: `jetty_core::panic_text` (`Option<&str>`) and `jetty_core::panic_message` (`&str`, with a fallback) replace
  the copies in `jetty-agents` and `jetty-ui`.

**Tech Stack:** Rust 1.100, edition 2024. `crossbeam-channel` and `thiserror` are already `jetty-context`
dependencies. No new dependency.

**Spec:** the issues.
- #281: `is_dir` on the cwd, the `metadata`/open/read in `read_head`, and the host's watch-poll `fs::metadata` have
  no time limit. A dead mount blocks the context host thread, so no terminal gets context until a restart. "A probe
  that does not return within a bound is abandoned and counted as unknown (the `ContextRetry` path), so the back-off
  applies and other terminals keep getting updates … cap the number of abandoned helper threads."
- #92: after `git init` or a submodule checkout in a subfolder already looked up, it keeps the outer repo until the
  256-entry cache clears.
- #93: `git_dirs` is keyed by `(RepoId, worktree)`. The main `.git` and a linked worktree's git dir can both map to
  `(repo, None)`, so `watch` may name the wrong `HEAD`.
- #298: the outer thread guard, the guarded sink send and the guarded provider call log a panic without its message.
  A pure helper in `jetty-core` would serve both crates.
- #98, the context-host items:
  - "the trailing refresh's due time comes from the drain time … fix: `due = max(due, started + refresh_min)`";
  - "`HostConfig::new(Duration::MAX, …)` overflows `Instant + Duration`";
  - "Move `host.rs`'s tests to `host/tests.rs`. Add tests for a same-drain locate plus refresh (one trailing resolve)
    and a trailing refresh surviving a poll resolve. Document the baseline-mtime race for a newly watched file."

**Binding:** `docs/engineering/standards.md` §1.3, §1.4, §2, §3. ADR-0028 (revised by Task 7).

## Already done (close or trim at landing)

- #98, "`push` and `push_once` disagree when `refresh_min` is 0": moot. `Host::new` floors `refresh_min` to
  `MIN_REFRESH` (1 ms) at `host.rs:239-243`.
- #98, "the panic test swaps the process-global panic hook": fixed in e6fc6278. `grep -n 'set_hook\|take_hook'
  crates/jetty-context/src/host.rs` prints nothing.
- #98, "split `router/workspaces.rs`": `crates/jetty-server/src/router/placement.rs` exists. #98, "`wire_name`
  duplicates `cut_chars`": `git grep -n 'fn wire_name' crates/jetty-server` prints nothing.
- #98's toast, notice-copy and router-test items stay open. They are jetty-server and jetty-ui work, not this plan's.
- #93 cannot happen through the host today. `Host::resolve` calls `watch` right after `resolve` for the same fact
  (`host.rs:487-493`), so the map entry is always the one just written. The provider API still answers wrongly for
  any other call order, and Task 5 removes that trap at no extra cost: #281 needs the watch list built inside
  `resolve` anyway.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| How #281 bounds filesystem calls | Unbounded, on the host thread | A `Prober` per owner. Each filesystem call runs on one kept worker, with a deadline. A stuck worker is abandoned and replaced. A path at or under a stuck one is refused at once, so one dead folder costs one thread, not one per retry. The host thread waits at most one deadline per probe. | Running the whole `resolve` on a worker: when it is stuck, the provider (its caches and back-off) is stuck with it, so every folder loses context. A worker per folder is a thread pool that ADR-0028 rejects. |
| Deadline and cap | – | 1 s per probe (`PROBE_TIMEOUT`); 16 abandoned workers per prober (`MAX_STUCK_PROBES`). A probe reaching the cap logs one `warn`. | A shorter deadline marks slow but healthy network folders as stuck. With no cap, sibling folders of a dead mount leak threads without bound. |
| What a stuck probe means | – | `ContextRetry`. `runner.failed(key)` starts the back-off, as #281 asks. In the poll, it means no change: the file keeps its last mtime. | Treating it as "not a repo" would clear a correct context because of a slow mount. |
| #93's fix | `git_dirs: HashMap<(RepoId, Option<String>), String>` (`git.rs:135`) | `watch(fact)` answers for the fact the last `resolve` returned, and is empty for any other. `ports.rs`'s `watch` doc says so. | Changing the port so that `resolve` returns the files with the fact: right too, but it touches the `jetty-core` port and every impl for no behaviour gain. Keying by git dir is impossible, because a fact holds no git dir. |
| #92's check | The cache is valid while `HEAD` is readable (`git.rs:166-170`) | Also no `.git` (a file or a folder) in any folder from the canonical cwd up to the worktree root, excluding the root itself. The check costs one `lstat` per level, usually 0 to 3. If the canonical cwd is not under the root, no walk is done (a documented limit). | A time-to-live: still stale inside the window, and it spawns `git` on every expiry. Always rediscovering: one `git` per refresh. |
| #98's overflow | `last + refresh_min` and `now + watch_poll` overflow (`host.rs:330-331, 385, 452`) | `Host::new` caps `watch_poll`, `refresh_min` and `probe_timeout` at `MAX_INTERVAL` = 1 day. Then no `Instant` sum can overflow. | Checked arithmetic at every sum: four call sites, each needing a "never" branch. |
| Where the panic helper lives | 3 production copies plus test helpers | `crates/jetty-core/src/panic_text.rs`, holding two fns. This plan swaps the `jetty-agents` (`guard.rs:18-27`) and `jetty-ui` (`link_worker/jobs.rs:334-340`) copies. `jetty-server`'s `router/panics.rs:242-248` belongs to the crash-survival plan and is left alone. `jetty-render`'s is a test helper owned by the renderer-opacity plan. | One fn: either `jetty-ui` loses its `Option` or every logger repeats the fallback text. |
| ADR-0028 | "revalidated by reading `HEAD`"; "One child at a time … no pool" | Revised in place (Task 7). It gains a defensive rule, "filesystem probes have a deadline", and the cache check. | An ADR that no longer describes the code. |

No decision is left for the owner.

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh context-host` (`~/Solutions/jetty-context-host`, branch
  `plan/context-host`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit. Report counts ("Passed: N, Failed: 0"). Show every
  new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-context`, `jetty-core`, `jetty-agents`, `jetty-ui`, `adr`, `plans`).
  Stage by path. Every commit carries `Refs #N` for its issue.
- Standards:
  - no `unwrap`/`expect` outside tests;
  - no sleep as synchronisation (waits are channel receives with a timeout);
  - no `#[cfg]` in core logic (the test hooks are `#[cfg(test)]` methods, not branches in logic);
  - every new item has rustdoc.
- Shared files. Edits to `crates/jetty-core/src/lib.rs` are additive: one `mod` line and one `pub use` line.
  `crates/jetty-core/src/ports.rs` changes only in the `ContextProvider` docs (lines 202-218).
- **Untouched.** Each of these prints nothing at every task:
  - `git diff main...HEAD -- scripts apps crates/jetty-server crates/jetty-config crates/jetty-vt crates/jetty-term
    crates/jetty-render crates/jetty-tray crates/jetty-dbus crates/jetty-platform tools
    crates/jetty-core/src/status.rs crates/jetty-core/src/notify.rs docs/engineering docs/superpowers/specs
    docs/adr/0058-the-chromes-colours-are-perceptual-roles.md docs/user/settings.md docs/user/keyboard.md`
  - `git diff --stat main...HEAD -- crates/jetty-ui crates/jetty-agents`, which names only
    `crates/jetty-ui/src/app/link_worker.rs`, `crates/jetty-ui/src/app/link_worker/jobs.rs` and
    `crates/jetty-agents/src/guard.rs`.
  - `docs/user/workspaces.md` belongs to the in-flight tab-bar-feedback branch. Only Task 8 edits it, after that
    branch has landed.
- Keep a ledger of rulings: each deviation, its reason, and its cost if wrong. At the end, write it into this file as
  "## Ledger of rulings" and report it.

## Review Focus

1. **A slow but live network folder.** A `stat` that takes 1.5 s is marked stuck and refused until it returns, then
   works again. Its terminals keep their last context in the meantime. Pinned by
   `a_stuck_probe_that_returns_frees_its_path` and `a_stuck_folder_probe_is_unknown_and_backs_off`.
2. **Many sibling folders of one dead mount.** Each costs one thread. At 16, every probe is refused, healthy folders
   included, until one returns: a limit stated in the ADR and the user doc. Pinned by
   `at_the_cap_every_probe_is_refused`.
3. **A symlinked cwd.** OSC 7 sends `$PWD`, which can contain symlinks. #92's walk runs over the canonical path.
   Pinned by `a_new_repo_inside_a_known_folder_reached_through_a_symlink_is_seen`.
4. **The `git` child on a dead mount** is killed after 2 s. Two waits stay unbounded:
   - the reap after `SIGKILL` (`runner.rs`, `wait_and_read`'s `child.wait()`), if the child sleeps unkillably;
   - the `PATH` search during the spawn, if a `PATH` entry is the dead mount.

   NOT MEASURED. Task 8 files an issue for both.
5. **A panic in a probe or a provider.** A probe panic comes back as `ProbeError::Panicked(message)`, and the worker
   survives. Every host log line carries the message. Pinned by
   `a_probe_that_panics_is_an_error_and_the_next_probe_runs` and the Task 2 log tests.

## File structure (after Task 7)

| File | Holds |
|---|---|
| `crates/jetty-core/src/panic_text.rs` | `panic_text`, `panic_message` and their tests |
| `crates/jetty-context/src/probe.rs` | `Prober`, `ProbeError`, `PROBE_TIMEOUT`, `MAX_STUCK_PROBES`, the `#[cfg(test)]` hooks `stall_under` and `settle` |
| `crates/jetty-context/src/probe/tests.rs` | the prober's tests |
| `crates/jetty-context/src/host.rs` | as today, plus `MAX_INTERVAL`, `HostConfig::probe_timeout`, the host's `Prober`; `#[cfg(test)] mod tests;` |
| `crates/jetty-context/src/host/tests.rs` | `host.rs`'s 29 tests, moved, plus this plan's new host tests |
| `crates/jetty-context/src/git.rs` | as today, plus `Cached { discovery, walk_from }`, `last: Option<(ContextFact, Vec<String>)>` in place of `git_dirs`, the provider's `Prober`, `GitConfig::probe_timeout`; `#[cfg(test)] mod tests;` |
| `crates/jetty-context/src/git/tests.rs` | `git.rs`'s 2 tests, moved, plus the stuck-probe tests |

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if it is not green. Record its counts and
      `cargo test -p jetty-context` (at aba7ddb1: lib 35, `fake_git` 16, `git` 14, `missing_git` 1) in the ledger.
- [ ] `git log --oneline aba7ddb1..main -- crates/jetty-context crates/jetty-core/src/lib.rs
      crates/jetty-core/src/ports.rs crates/jetty-agents/src/guard.rs crates/jetty-ui/src/app/link_worker.rs
      crates/jetty-ui/src/app/link_worker docs/adr/0028-git-context-and-workspaces.md`. For each commit, read its
      diff and adjust the tasks with a ruling.
- [ ] Re-locate the lines this plan cites:
      - `grep -n 'fn discover\|fn read_head\|fn remember_git_dir\|fn watch\|git_dirs\|is_dir()\|is_file()' crates/jetty-context/src/git.rs`
      - `grep -n 'fn run_guarded\|fn send\|fn poll\|fn resolve_all\|fn resolve\b\|fn modified\|refresh_min)\|watch_poll)\|#\[cfg(test)\]' crates/jetty-context/src/host.rs`
      - `git grep -n 'downcast_ref::<&' crates/jetty-agents crates/jetty-ui crates/jetty-server/src`

      Record them.

## Task 1: The host and git unit tests move to their own files

- **Files:** Create `src/host/tests.rs` and `src/git/tests.rs`. Modify `src/host.rs` (tests from line 538) and
  `src/git.rs` (tests from line 358).
- **Requirement:** a pure move, `#[cfg(test)] mod tests;`. The 29 and 2 tests keep their names and assertions; only
  `use` lines change.
- [ ] Move both. Run `cargo test -p jetty-context --lib`: 35 passed. Run the untouched check and `scripts/check.sh`.
      Commit: `refactor(jetty-context): the host and git unit tests load from their own files` (`Refs #98`).

## Task 2: A panic's message, from one jetty-core helper, in every context host log

- **Files:** Create `crates/jetty-core/src/panic_text.rs`. Modify `crates/jetty-core/src/lib.rs`,
  `crates/jetty-context/src/host.rs` and `src/host/tests.rs`.
- **Interfaces (Produces):**
  - `pub fn panic_text(payload: &(dyn std::any::Any + Send)) -> Option<&str>`: the text of a `&'static str` or a
    `String` payload, else `None`.
  - `pub fn panic_message(payload: &(dyn std::any::Any + Send)) -> &str`: `panic_text`, or
    `"(the panic payload was not text)"`, the text `jetty-agents` logs today.
  - Both are re-exported from `jetty_core`'s root.
- **Tests, `panic_text.rs`:** `a_str_or_string_payload_is_its_text`:
  - `panic!("literal")` → `Some("literal")`;
  - `panic!("formatted {n}")` → `Some("formatted 3")`;
  - `panic_any("lit")` → `Some`.

  `another_payload_is_not_text`, adversarial:
  - `panic_any(7_u8)` → `None`;
  - `panic_any(Box::new("boxed"))` → `None` (a boxed `&str` is not a `&str`);
  - `panic_message` of either gives the fallback.

  Build each payload with `catch_unwind`, as `jetty-agents` `guard.rs`'s `payload_of` does.
- **Host sites (Consumes `panic_message`).** Each logs `message = panic_message(&*payload)` next to its fields:
  - `run_guarded` (`host.rs:128`);
  - `send` (`:135-137`);
  - `Drop`'s `join` (`:191`);
  - `resolve`'s provider guard (`:504`).
- **Tests, `host/tests.rs`.** Capture logs on the test thread with `tracing::subscriber::with_default` and a writer
  like `tests/missing_git.rs`'s `Captured`.
  - `a_panicking_provider_is_logged_with_its_message`: `Host::new` with a provider that panics `"provider says no"`.
    `host.resolve("/f/a")` logs a line containing that text.
  - `a_panicking_sink_is_logged_with_its_message`: `send` with `PanicOnNthSink { panic_on: 1 }` logs
    `"the sink panics on answer 1"`.
  - `a_panicking_host_thread_is_logged_with_its_message`:
    - state: a provider whose `id()` panics `"id panics"`; `id` runs outside the guard (`host.rs:486`), so the panic
      unwinds out of `run`;
    - queue a `Locate` on an unbounded channel, then call `run_guarded(Host::new(..), &rx)` on the test thread;
    - its log contains `"id panics"`.
  - `drop_returns_at_once_when_the_thread_died_of_a_panic` (exists) also asserts the captured log contains
    `"the thread dies"`.
  - Show each failing once by logging without `message`, then restore.
- [ ] Helper and its tests. Run `cargo test -p jetty-core --lib panic_text`: 2 passed. Commit:
      `feat(jetty-core): panic_text and panic_message turn a panic payload into text` (`Refs #298`).
- [ ] Host sites and tests. Run `cargo test -p jetty-context --lib`: 38 passed. Run the untouched check and
      `scripts/check.sh`. Commit: `fix(jetty-context): a caught panic is logged with its message` (`Refs #298`).

## Task 3: The agents guard and the link worker take their panic text from jetty-core

- **Files:** Modify `crates/jetty-agents/src/guard.rs`, `crates/jetty-ui/src/app/link_worker.rs` (`:53`, `:114`)
  and `crates/jetty-ui/src/app/link_worker/jobs.rs` (`:334-340`).
- **Requirement:**
  - `guard.rs`'s `message` goes. `guarded` logs `jetty_core::panic_message`. Its two `message` tests go too (Task 2's
    `jetty-core` tests carry the same assertions), and `a_panic_is_none_and_a_value_is_some` stays.
  - `jobs.rs`'s `panic_text` goes. `link_worker.rs` calls `jetty_core::panic_text`.
  - No behaviour change: same texts, same `Option`.
- [ ] Run `cargo test -p jetty-agents --lib guard`, then `cargo test -p jetty-ui --lib link_worker`, with counts.
      Then the untouched check and `scripts/check.sh`. Two commits:
      `refactor(jetty-agents): the adapter guard takes its panic text from jetty-core` and
      `refactor(jetty-ui): the link worker takes its panic text from jetty-core` (both `Refs #298`).

## Task 4: The context host's trailing refresh and interval bounds

- **Files:** Modify `src/host.rs` and `src/host/tests.rs`.
- **Requirement:**
  - Trailing due: in `resolve_all`, after `last_resolve = Some(started)` (`host.rs:415`), a `due` still owed becomes
    `max(due, started + refresh_min)`.
  - Cap: `const MAX_INTERVAL: Duration` = 1 day. `Host::new` clamps `watch_poll` and `refresh_min` to
    `MIN_REFRESH..=MAX_INTERVAL` (`host.rs:239-243`).
  - Document the baseline race in a comment at the baseline read (`host.rs:446-450`). A watched file that changes
    between the provider's read and this baseline is first noticed at its next change, or at the next refresh.
- **Tests (unit, on `Host` directly, with `provider(Ok(Some(fact("a"))))` and `quiet_sink()` from
  `host/tests.rs`):**
  - `a_trailing_refresh_waits_refresh_min_after_its_resolve`:
    - drain time `now = Instant::now().checked_sub(10 s)`;
    - `apply(Locate(t, "/f/a"), now)`, then `apply(Refresh(t), now)`, then `resolve_all(jobs)`;
    - the tracked `due >= last_resolve + refresh_min`.
    - Fails without the `max`: `due` is 9 s before `last_resolve`.
  - `a_locate_and_refresh_in_one_drain_resolve_once_then_trail`, the same drain with a real `now`:
    - `jobs == [Job::Terminal(t)]` (one);
    - `due == Some(now + refresh_min)`;
    - after `resolve_all`, `take_due(due)` owes exactly one job, and `take_due(due)` called again owes none.
    - Show it failing once with `apply`'s same-drain branch (`host.rs:323-328`) replaced by `tracked.last_resolve`:
      the job is owed twice.
  - `a_trailing_refresh_survives_a_poll_resolve`:
    - state: as above with `due` set, plus `tracked.watch = [file]` from `temp_file`, a baseline in `mtimes`, and
      `next_poll = Some(now)`;
    - `touch(file, 7)`, then `poll(now, &mut jobs)` owes `t`;
    - `resolve_all(jobs)` leaves `due` `Some` and at least `last_resolve + refresh_min`.
    - Show it failing once with `resolve_all` clearing `due` (at `host.rs:414`).
  - `a_huge_interval_is_capped`, adversarial:
    - `HostConfig::new(Duration::MAX, Duration::MAX)` gives `cfg.watch_poll == cfg.refresh_min == MAX_INTERVAL`;
    - then `apply(Locate)`, `resolve_all`, `apply(Refresh)`, and `poll` with a watched file run without a panic.
    - Fails without the cap: "overflow when adding duration to instant".
- [ ] Write the tests. Show each failing as named. Implement. Run `cargo test -p jetty-context --lib host::`:
      36 passed. Run the untouched check and `scripts/check.sh`. Commit:
      `fix(jetty-context): a trailing refresh waits refresh_min after its resolve; host intervals are capped`
      (`Refs #98`).

## Task 5: A new repo inside a known folder is found; watch names only its own git dir

- **Files:** Modify `src/git.rs` and `tests/git.rs`.
- **Interfaces (Produces, used by Task 6):**
  - `struct Cached { discovery: Discovery, walk_from: Option<String> }` replaces the `discoveries` value.
    - `walk_from` is the canonical cwd (`std::fs::canonicalize`), stored at discovery.
    - It is set only when the worktree is `Some(top)` and the canonical cwd is strictly under `top` (a prefix
      ending in `/`); otherwise `None`.
  - `fn nested_repo_between(from: &str, top: &str) -> bool`, private:
    - true if any folder from `from` up to `top` (excluding `top`) has a `.git` entry (`symlink_metadata` `Ok`, a
      file or a folder);
    - also true on any error other than `NotFound`, so a folder that cannot be checked is discovered again.
  - The cache hit (`git.rs:166-170`) needs `read_head` to be `Some` and, when `walk_from` is set, `!nested_repo_between`.
  - `last: Option<(ContextFact, Vec<String>)>` replaces `git_dirs` and `remember_git_dir`.
    - `resolve` computes the watch list (today's `watch` body, `git.rs:302-322`) and stores it with the fact it
      returns.
    - `watch(fact)` returns the stored list if `fact` equals the stored fact, else empty.
    - `ports.rs:217-218`'s doc: "`watch` is asked right after `resolve` returned `fact`; a provider may answer only
      for the fact its last `resolve` returned."
- **Tests (`tests/git.rs`, real git, `repo_with_commit`/`git`/`canon` from `tests/common`):**
  - `a_new_repo_inside_a_known_folder_is_seen`:
    - state: a repo `r` with folder `r/a/b`, already resolved to `r`;
    - `git init -q` in `r/a`, the middle folder (adversarial: not the cwd);
    - a new resolve gives `repo == r/a/.git` and `worktree == r/a`.
  - `a_worktree_added_inside_a_known_folder_is_seen`, where `.git` is a file:
    - state: an empty `r/wt`, already resolved to `r`;
    - `git worktree add -q wt -b x` from `r`;
    - the same repo, `worktree == r/wt`, branch `x`.
  - `a_new_repo_inside_a_known_folder_reached_through_a_symlink_is_seen`:
    - state: `link → r`, with the cwd given as `<tmp>/link/a/b` (not canonical);
    - `git init` in `r/a`;
    - the inner repo is found.
    - This test also checks that `--show-toplevel` is canonical. If it is not, record a ruling and canonicalize
      `top` too.
  - `a_known_subfolder_refreshes_without_spawning`:
    - state: `counting_git`, folder `r/a/b`;
    - two resolves, and the count stays 1.
    - Show it failing once with the walk including `top`, where `r/.git` counts as nested.
  - `watch_names_only_the_git_dir_of_the_last_resolve`:
    - state: `main` plus a linked `wt` on `feat`, as in `watch_names_head`;
    - `resolve(main/.git)` gives F1, and `watch(F1) == [main/.git/HEAD]`;
    - `resolve(main/.git/worktrees/wt)` gives F2 (worktree `None`, branch `feat`), and
      `watch(F2) == [main/.git/worktrees/wt/HEAD]`;
    - `watch(F1)` must not contain `worktrees/wt/HEAD`. It fails today.
  - The existing `watch_names_head`, `watch_names_the_reftable_list` and `reftable_worktree_switch_is_watched` stay
    green unchanged.
- [ ] The #92 tests, failing. Implement `Cached` and the walk. Run `cargo test -p jetty-context --test git`:
      18 passed. Commit: `fix(jetty-context): a new repo inside a known folder is found` (`Refs #92`).
- [ ] The #93 test, failing. Implement `last`. Update the `ports.rs` doc. Run `cargo test -p jetty-context`, with
      counts, then the untouched check and `scripts/check.sh`. Commit:
      `fix(jetty-context): watch names only the git dir its last resolve found` (`Refs #93`).

## Task 6: The prober, and the git provider's filesystem calls through it

- **Files:** Create `src/probe.rs` and `src/probe/tests.rs`. Modify `src/lib.rs` (`mod probe;`), `src/git.rs` and
  `src/git/tests.rs`.
- **Interfaces (Produces):**
  - `pub(crate) const PROBE_TIMEOUT: Duration` = 1 s; `pub(crate) const MAX_STUCK_PROBES: usize` = 16.
  - `#[derive(Debug, thiserror::Error)] pub(crate) enum ProbeError`, with variants:
    - `TimedOut(Duration)`;
    - `Blocked(String)`: a stuck probe's path;
    - `Full(usize)`;
    - `Spawn(std::io::Error)`;
    - `Panicked(String)`: made with `jetty_core::panic_message`.
  - `pub(crate) struct Prober`, with:
    - `fn new(timeout: Duration) -> Self`, which clamps `timeout` to 1 ms ..= 1 day;
    - `fn run<T: Send + 'static>(&mut self, path: &str, f: impl FnOnce() -> T + Send + 'static) -> Result<T, ProbeError>`.
  - `run`'s rules, in order:
    1. Drop the stuck workers that have ended.
    2. `Blocked` if `path` equals a stuck path or is under one. "Under" means a prefix followed by `/`, so `/mnt/ab`
       is not under `/mnt/a`.
    3. `Full` at `MAX_STUCK_PROBES` (one `warn` per prober while it stays full).
    4. Send `f` to the kept worker, started on first use and named `jetty-ctx-probe`. It inherits the host thread's
       nice value.
    5. Wait up to the timeout. On a timeout, the worker joins the stuck list with `path` (one `warn` naming the
       path), and the next probe starts a new one.

    A panic in `f` is caught on the worker: `Panicked(message)`, and the worker lives on. Dropping a `Prober` never
    waits.
  - `#[cfg(test)] fn stall_under(&mut self, prefix: &str) -> crossbeam_channel::Sender<()>`. The worker blocks
    before running a probe at or under `prefix` until the returned sender is dropped.
  - `#[cfg(test)] fn settle(&mut self, within: Duration) -> bool`. It waits on each stuck worker's end signal (a
    channel that disconnects when the thread ends), drops the ended ones, and is true when none are left.
  - `GitConfig` gains `pub probe_timeout: Duration` (from `from_env`: `PROBE_TIMEOUT`; listed in `Debug`).
    `GitProvider` holds `prober: Prober`.
  - `#[cfg(test)] pub(crate) fn stall_probes_under(&mut self, prefix: &str) -> Sender<()>` on `GitProvider`, for
    Task 7.
- **Git provider rule:** every filesystem call runs through `self.prober`:
  - `is_dir` (`git.rs:176`);
  - both `read_head`s (`:167`, `:201`);
  - the walk and `canonicalize`;
  - the reftable `is_file`s.

  The cache-hit check is one probe (`read_head` plus the walk) on the cwd. A `ProbeError` gives
  `self.runner.failed(&key); Err(self.unknown(&key))`, where `key` is the one `discover` computes (`git.rs:171-175`).
  The discovery stays cached.
- **Tests, `probe/tests.rs` (timeout 50 ms, `WAIT` 5 s):**
  - `a_probe_gives_its_value_on_one_kept_worker`: two probes return `thread::current().id()`, and they are equal.
  - `a_stuck_probe_is_abandoned_and_the_next_runs_on_a_new_worker`:
    - the probe on `/mnt/a` blocks on a gate and gives `TimedOut`;
    - a probe on `/elsewhere` gives `Ok`, from a thread id other than the first worker's.
  - `a_path_under_a_stuck_probe_is_refused_at_once`:
    - state: `/mnt/a` stuck;
    - `/mnt/a` and `/mnt/a/b` give `Blocked`, and their closures never run (each sends on a channel; nothing
      arrives);
    - `/mnt/ab` runs (adversarial: shares the prefix).
  - `a_stuck_probe_that_returns_frees_its_path`: drop the gate; `settle(WAIT)` is true; then `/mnt/a/b` gives `Ok`.
  - `at_the_cap_every_probe_is_refused`:
    - state: 16 probes stuck on `/s/0` to `/s/15`;
    - `/elsewhere` gives `Full`, and its closure does not run;
    - release one gate and `settle`; then `/elsewhere` gives `Ok`.
  - `a_probe_that_panics_is_an_error_and_the_next_probe_runs`: `Panicked("probe says no")`, then `Ok` on the same
    worker.
  - Show the refusal tests failing once with rule 2 dropped, and the cap test with rule 3 dropped.
- **Tests, `git/tests.rs` (`GitConfig::from_env()` with `probe_timeout` 50 ms, `program` a missing path, and `now`
  a fixed clock):**
  - `a_stuck_folder_probe_is_unknown_and_backs_off`:
    - state: a temp folder D with `stall_probes_under(D)`;
    - `resolve(D)` gives `Err(ContextRetry { after: backoff_start })`, 5 s. It is not 60 s, which would mean `git`
      was spawned and found missing.
    - A second `resolve(D)` is `Err` too, and the prober's stuck count stays 1.
  - `a_stuck_head_read_keeps_a_cached_folder_unknown`:
    - state: `discoveries` seeded with a `Cached` for cwd D, whose `git_dir` is a temp folder holding `HEAD` →
      `ref: refs/heads/main`, plus `stall_probes_under(git_dir)`;
    - the result is `Err` (not `Ok(None)`, not a `git` run), with the back-off on the common dir;
    - after the gate is dropped and `settle`, the result is `Ok(Some)` with branch `main`.
- [ ] Write the tests. They fail to compile. Implement. Run `cargo test -p jetty-context`, with counts. Show the named
      breaks. Run the untouched check and `scripts/check.sh`. Commit:
      `fix(jetty-context): the git provider's filesystem calls have a deadline` (`Refs #281`).

## Task 7: The watch poll has a deadline; the contract and ADR-0028 say so

- **Files:** Modify `src/host.rs`, `src/host/tests.rs`, `src/lib.rs` (module doc, lines 5-8),
  `crates/jetty-core/src/ports.rs` (`:209-211`) and `docs/adr/0028-git-context-and-workspaces.md`.
- **Requirement:**
  - `HostConfig` gains `probe_timeout` (default `PROBE_TIMEOUT`, `with_probe_timeout`, clamped like Task 4's
    intervals). `Host` holds `prober: Prober`.
  - `poll`'s `modified(file)` (`host.rs:375`) and the baseline read (`:448`) go through it. On `Err`, the file is
    skipped: no job, and `mtimes` keeps its old entry, or gets none for a new file.
  - Docs:
    - the `ContextHost` doc (`host.rs:153-155`) and `ports.rs:209-211`: every filesystem call a provider makes has
      a deadline, after which the answer is `Err(retry)`;
    - `lib.rs`: providers block only within bounds.
  - ADR-0028, revised in place:
    - status `; revised 2026-12-14 (#281, #92)`;
    - the cache sentence (`:29-30`) gains the nested `.git` check;
    - the wrapper list (`:36-50`) gains "Filesystem probes have a deadline" (1 s, a kept worker, abandon and refuse,
      16 stuck at most, then all refused);
    - a `## Revisions` entry quoting the replaced text.
- **Tests (`host/tests.rs`):**
  - `a_stuck_watch_file_is_skipped_and_others_still_change`:
    - state: `Host::new` with `provider(..)` and `with_probe_timeout(50 ms)`; t1 watching file A and t2 watching
      file B (`temp_file`), both with baselines; `next_poll = Some(now)`; `host.prober.stall_under(A)`;
    - `touch(B, 7)`, then `poll` owes only t2, and A's `mtimes` entry is unchanged;
    - a second poll is refused at once (the stuck count stays 1);
    - drop the gate, `settle`, `touch(A, 9)`, and the next poll owes t1.
    - Show it failing once with `poll` recording `None` for a probe that errs: A's entry changes, and the next poll
      owes t1 although A was never touched.
  - `a_stuck_folder_does_not_stop_other_terminals`:
    - state: a `GitProvider` with `probe_timeout` 50 ms and `stall_probes_under(D1)`, started through `HostSpawner`
      with a `ChannelSink`;
    - `locate(t1, D1)`, then `locate(t2, "<tmp>/missing")`;
    - t2's empty context arrives within `WAIT`, and no answer for t1 arrives.
    - Show it failing once with `Prober::run` waiting without a timeout (`recv`): t2 never arrives.
  - `host_config_defaults_to_the_plan_values` also asserts `probe_timeout == 1 s`.
- [ ] Write the tests and show them failing. Implement. Run `cargo test -p jetty-context`, with counts, the untouched
      check and `scripts/check.sh`. Commits:
      `fix(jetty-context): the watch poll's file checks have a deadline` (`Refs #281`) and
      `docs(adr): ADR-0028 bounds filesystem probes and finds nested repos` (`Refs #281 #92`).

## Task 8: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then `git log --oneline <old-base>..main --
      crates/jetty-context crates/jetty-core/src/lib.rs crates/jetty-core/src/ports.rs crates/jetty-agents
      crates/jetty-ui/src/app/link_worker* docs/adr/0028-git-context-and-workspaces.md`, and re-read each change
      against this plan's code. Other wave-1 plans that may have landed first:
      - status-notify: `jetty-core` `lib.rs`;
      - crash-survival: `router/panics.rs`.

      Rebuild. Run `scripts/check.sh` with every count, and the untouched check.
- [ ] `docs/user/workspaces.md`:
      - Check that tab-bar-feedback has landed (`git log --oneline main -- docs/user/workspaces.md`). If it has not,
        stop and ask the owner.
      - Then remove the "A new repository inside a known one" known limit (`:363-364`).
      - Add one: "A folder on an unresponsive network mount keeps its last context; when many such folders hang at
        once, context pauses for every terminal until one answers."
      - Commit: `docs(user): nested repos are found; an unresponsive mount keeps its last context`
        (`Refs #92 #281`).
- [ ] File issues, and record their numbers in the ledger:
      1. Review Focus 4: the `git` child's reap after `SIGKILL` and the spawn's `PATH` search are unbounded.
      2. If `git grep -n 'downcast_ref::<&' crates/jetty-server/src/router/panics.rs` still prints a line:
         "jetty-server's router keeps its own panic-text helper; use `jetty_core::panic_text`".
- [ ] Write "## Ledger of rulings" into this file: the base sha, Task 0's counts, each ruling. Commit:
      `docs(plans): the context host plan's ledger of rulings` (`Refs #281`).
- [ ] Land: `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] Issues, each with the landed sha:
      - Close #281, #92 and #93 with `gh issue close N --comment "landed in <sha>: <one line>"`.
      - Close #298 too. Its comment names the copy left in jetty-server and the issue filed for it.
      - Comment on #98. What landed: the test move, the same-drain tests, the trailing due, the interval cap, the
        baseline note. What is already done (from this plan's "Already done"). What is left: the toast edges, the
        notice copy, the router tests.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`:
      - walk it section by section: what shipped lives in ADR-0028 and the crate docs; anything still open becomes
        an issue;
      - `git grep -n 2026-12-14-context-host` and de-link each hit;
      - delete the file, and commit `docs(plans): retire the context host plan`, naming the sha that holds its last
        version;
      - land it with `scripts/land.sh`.
- [ ] Remove the worktree and the `plan/context-host` branch. Report: the ledger, the counts, the issues filed, and
      Review Focus 4 as NOT MEASURED.

## Ledger of rulings

Base: 280bf174; rebased onto 695c7c3f before the close. Task 0 at 280bf174: `scripts/check.sh` green, cargo Passed:
5948, Failed: 0, Ignored: 40. `cargo test -p jetty-context`: lib 35 (host 29, git 2, parse 4), `fake_git` 16, `git`
14, `missing_git` 1. No commit since aba7ddb1 touched this plan's paths.

- **Line numbers.** `git.rs` had drifted (cache hit 148-152, `is_dir` 158, `watch` 284-305, tests from 340); the
  current lines were used. Cost if wrong: none.
- **`docs/user/workspaces.md`.** First deferred because tab-bar-feedback had not landed; it landed (5c1a6b6a) before
  the close, so the edit was made. Cost if wrong: none.
- **Same-drain test.** `due == now + refresh_min` is asserted after the two `apply`s; `take_due` runs at the
  post-resolve `due`, which the `max` moves to `started + refresh_min`. Cost if wrong: none.
- **Interval clamp in `Host::new`,** not `HostConfig::new` (the floor already lived there; public fields can be set
  after construction). `a_huge_interval_is_capped` asserts the host's `cfg`. Cost if wrong: a `HostConfig` can hold
  `Duration::MAX`, harmless since only `Host` reads it.
- **`last` is cleared at the start of each `resolve`,** so `watch` is empty after `Ok(None)` or `Err`. Cost if wrong:
  none (the host asks `watch` only after `Ok(Some)`).
- **`--show-toplevel` is canonical** (the symlink test passes), so `top` is not canonicalized. Cost if wrong: such a
  git skips the walk, the old behaviour.
- **The cache hit is two probes,** `HEAD` keyed on the git dir, then the walk keyed on the canonical cwd. The plan
  said one probe on the cwd, but its own `a_stuck_head_read_keeps_a_cached_folder_unknown` stalls the git dir.
  Refusals stay exact per path; a stuck `HEAD` returns before the walk. Cost if wrong: one extra round-trip.
- **Test gates** live in an always-present `Prober` field filled only by `#[cfg(test)] stall_under`, so `run` and the
  worker have no `#[cfg]` branch; `stuck()` is a test accessor. Cost if wrong: one empty `Vec` per prober.
- **A stalled `canonicalize` returns unknown before the discovery is cached;** a stuck `/` refuses every path. Cost
  if wrong: none found.
- **A full answer resets the repo's back-off,** at the end of `resolve`, after any `git` lookup (a placeholder
  `HEAD`'s `git` answers first). Found in review: without it, non-consecutive stalls doubled a cached repo's retry to
  300 s. Cost if wrong: a sibling folder's `git` back-off can be reset early (#609).
- **A `Full` refusal does not grow the back-off.** It answers `Err(retry)` at the folder's current back-off, at least
  5 s. `TimedOut`, `Blocked`, `Spawn` and `Panicked` still count as failures. This narrows the plan's "a `ProbeError`
  gives `runner.failed`": #281 asks the back-off for a probe that does not return, and `Full` says nothing about the
  folder. Cost if wrong: during a full outage healthy folders retry every 5 s, each refused at once.
- **The panic log field is `panic`, not `message`.** `tracing` stores the format string as `message`, so the plan's
  `message =` made two fields of one name; jetty-server and jetty-ui already use `panic`. Cost if wrong: none.
- **The panic-log tests share a process-wide lock** with the host rigs whose provider or sink panics, and run their
  closure once before installing the scoped subscriber. Found when `a_panicking_sink_is_logged_with_its_message`
  failed 4 in 150 runs (tracing's per-callsite interest cache raced other tests); 0 in 400 after. Cost if wrong: those
  tests run one at a time.
- **Tests that need a healthy answer use a 250 ms probe deadline,** not 50 ms; the stall tests are gated, so they time
  out at any deadline. Under 64 CPU hogs: 1 failure in 200 runs before, 0 in 200 after. Cost if wrong: about 1 s added
  to the suite.
- **The poll clones one path per probe** (the closure must be `'static`). Cost if wrong: a small allocation every 2 s.
- **No second fix wave.** The last re-review's remaining item was comment text (each probe's granularity); the
  controller fixed it directly. Cost if wrong: that comment text had no separate review.
- **Deferred to issues:** #606 (Review Focus 4: the reap after `SIGKILL` and the `PATH` search have no deadline, NOT
  MEASURED), #607 (jetty-server's own panic-text helper), #608 (a stray `.git` starts `git` on every lookup), #609 (a
  sibling's back-off reset), #610 (no cool-down after a slow path returns), #611 (refusal by path, not by mount).
- **Dropped review minors:** a worktree at `/` never walks; a non-UTF-8 canonical cwd skips the walk (both fall back
  to the old behaviour); the drop test fails by hanging rather than by assert.

Close, at 2aa7225c on 695c7c3f: `scripts/check.sh` green, cargo Passed: 6176, Failed: 0, Ignored: 40; script tests
Passed: 251, Failed: 0. `cargo test -p jetty-context`: lib 57, `fake_git` 16, `git` 19, `missing_git` 1. The untouched
check prints nothing; the jetty-ui and jetty-agents stat names only the three allowed files.
