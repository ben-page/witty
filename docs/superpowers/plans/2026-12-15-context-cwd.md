# Context Folder Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none. #651's design is the owner's ruling. The rest changes no setting, no copy and no wire message.

**Goal:** A dead mount behind a symlinked folder costs one 1 s deadline, not one per folder (#651). A new tab is never
placed by the context of a folder its terminal has left (#95). A new terminal's folder is read once and asked about once
(#97's item). jetty-context's two oversized test files are split (#649).

**Architecture:** one answer to "which folder is this terminal in, and what do we know about it".
- jetty-core: a context request carries a `ContextFolder`: the logical folder (shown, and what a new tab starts in) and,
  when known, the canonical one. Every answer names the folder it is for.
- jetty-context: the git provider works in the canonical folder once it has checked that both name the same folder. It
  falls back to the logical one when they differ, so a canonical folder can save time but never give a wrong answer.
- jetty-server: one function reads a terminal's folder, at most one `/proc` read, on the router thread. One small type
  remembers what was asked and whether it was answered. Duplicate requests, late answers and "is this context current?"
  are all settled there.
- jetty-platform: `proc_cwd` can no longer wait on a dead mount.

**Tech Stack:** Rust 1.100, edition 2024; `rustix` (`statx`, already a dependency). No new dependency, no protocol change.

**Spec:** the issues.
- #651, owner ruling: "The context lookup takes the shell's canonical folder (`/proc/<pid>/cwd`, via
  `jetty_platform::proc_cwd`) alongside the logical one, probes the canonical one, and keeps the logical one for display."
- #95: "`known_context` can be stale against the folder read from `/proc`, so under auto workspace per repo a new tab can
  go to the old repo's workspace."
- #97, one item: "`set_cwd` counts `Observed(p)` then `Reported(p)` for the same path as a change, so each new integrated
  terminal gets two locates; `observe_cwds` → `locate_terminal` → `known_cwd` reads `/proc` a second time; the locate after
  a spawn reads `/proc` though `SpawnTerminal` carries the folder." Its rule: "Fix if a new terminal locates more than once."
- #649: split `src/host/tests.rs` (1253 lines) and `tests/fake_git.rs` (710) by responsibility, with no test changes.

**Binding:** `docs/engineering/standards.md` §1.1, §1.3, §1.4, §2, §3, §6; ADR-0004, 0028 (revised here), 0038, 0052, 0056.

## Already done (close or trim at landing)

- **#96, "Context for terminals in detached workspaces that don't report OSC 7":** done in 21fbc19c.
  `Router::observe_unshown_cwds` (`router/context.rs:39`) runs on every fourth busy poll (2 s, `UNSHOWN_EVERY`,
  `router/status/tracker.rs:20`), from `router/serve.rs:198`. `detached_terminal_cd_is_located`
  (`crates/jetty-server/tests/context.rs`) pins it. Only ADR-0028 still says it is missing (Consequences, "Terminals of
  detached workspaces …", and "for terminals shown in a window" in D3). Task 6 corrects it.
  - **Idle cost:** one `open` and one `readlink` per hidden terminal with no OSC 7, per 2 s, with no extra wake-up. The
    pair took about 1 µs here (Python loop, load 2). So 30 hidden terminals cost about 0.002% of one core, and the
    1,024 of a full workspace about 0.05%, against the 0.20% idle budget. Terminals that report OSC 7 cost nothing.
- The rest of #96 and #97 is not this plan's.

## Facts the tasks rest on (checked at 9d1090dc)

- **The ruling's premise holds.** On a FUSE mount whose server had stopped answering (raw `/dev/fuse` in `unshare -rm`):
  `readlink /proc/<pid>/cwd` returned at once and sent the server nothing. NFS: NOT MEASURED.
- **`proc_cwd` can hang the router today.** For a path ending in ` (deleted)` it calls `statat`
  (`jetty-platform/src/unix/procfs.rs:60`). On that same mount a plain `stat` hung (one `GETATTR` sent), while `statx`
  with `AT_STATX_DONT_SYNC` returned the link count and sent nothing.
- **`/proc/<pid>/cwd` is the shell's folder only.** `TerminalIo::cwd` reads the process the terminal started
  (`jetty-pty/src/io.rs:432`). A nested shell, `sudo -s` or `distrobox` that reports OSC 7 is in another folder.
- **#95 is live:** `known_context` (`router/launch.rs:156`) returns the source terminal's stored context whatever folder it
  was for. It is stale between a `cd` and the answer: up to 500 ms shown, 2 s hidden, or 1 s and more on a slow mount.
- **The host does not say when a context still holds.** After a `cd` inside one repo the context is equal, so nothing is
  sent (`host.rs`, `resolve_all`: `changed`). The router cannot learn that the new folder has been answered.
- **Two locates per terminal are live:** spawn (`router.rs:449`), then the first OSC 7, because `set_cwd` is true for
  `Observed(p)` → `Reported(p)` (`lifecycle.rs:689`).
- **`RouterMsg::Context` answers for a folder already left** still adopt and offer (`router/context.rs:88`).
- **From links-hover (lands first):** `jetty_platform::probe` holds `Prober`, `ProbeGuard`, `PathKind` and the test hooks
  (feature `testing`). `run_canonical` is unchanged. `Prober::run_walk(path, |walk| …)` with `walk.step(canonical)` names
  each folder before it is touched, so a stuck walk takes the mount it is on.

## The rule, case by case

`L` is the logical folder, `C` the canonical one. The router sends `C` only when all hold: `/proc` gave it; the shell is in
this server's mount namespace; and, when `L` was reported, the shell itself is in the foreground. The provider then uses
`C` if `L == C` as text, or if `stat(C)` and `stat(L)` name one folder (device and inode). Otherwise it uses `L` as today.

| Case | `L` | `C` | Looked up |
|---|---|---|---|
| Shell with OSC 7, plain folder | reported | same text | `C`, no extra call |
| Shell with OSC 7 in `~/nfs/p`, `~/nfs → /mnt/nfs` | `~/nfs/p` | `/mnt/nfs/p` | `C`. If `/mnt/nfs` is dead, the stat of `C` takes the mount. |
| Shell with no OSC 7 | `C` | from `/proc` | `C` |
| `ssh` in front | last local report (a remote one is refused) | not sent (shell not in front) | `L`, as asked before |
| A nested shell, `sudo -s` or a program that reports `L` | reported | not sent | `L` |
| The shell moved on between its report and the read | old `L` | new folder | They differ: `L`. The next report asks again. |
| A report racing with the foreground check | `L` | another folder | They differ: `L` |
| A re-pointed symlink (`current → r2`, shell still in `r1`) | `current` | `r1` | They differ: `L`, as today |
| Deleted folder (`… (deleted)`) | last known | none | `L`: a folder made there again is found, else no context |
| Permission denied (`exec sudo -s`, a setuid program) | last known | none | `L` |
| The shell is in another mount namespace (`unshare -m`, `nsenter`) | reported, or `/proc`'s text as today | not sent | `L` as given: that text may name another folder here |
| `chroot` | inside path | full path, right for us | They differ: `L`, as today |
| Process gone, not UTF-8, a platform with no `/proc` | last known | none | `L`. A port implements two `TerminalIo` methods; nothing else changes. |
| Saved or reopened folder, a profile's path | that path | none | `L` |

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Who reads `/proc/<pid>/cwd` | The router thread, per look | Still the router thread. The read never reaches the mount (measured), takes about 1 µs, and the router needs it for titles anyway. Task 4 removes its one blocking case. | Reading on the context thread needs the pid and its lifetime there, and the router would still read it for titles. |
| How often | 500 ms shown, 2 s hidden, only with no OSC 7 | Same polls. Also once when a terminal starts, reports a new folder, or prompts with the shell in front. No new timer. | Polling reporting terminals too doubles the idle reads for nothing: a shell changes folder only before a prompt. |
| Trusting `C` | – | Checked against `L` on every lookup that has both and they differ as text: two probe calls. | Trusting it gives a nested shell its parent's repo, and a re-pointed link the old one. |
| `C` stuck, so it cannot be checked | – | Unknown: the last context stays, retried as for any stuck folder. | Trying `L` next costs the second deadline the ruling removes. |
| A filesystem whose inode numbers change between calls | – | They differ, so `L`: right context, old cost. | – |
| `.git` walk | Refuses only its path | Announces each level with `run_walk`, so a stuck walk takes the mount of the level it is on. | Folders of a linked worktree whose git dir is on a healthy disk would still cost one deadline each. |
| Stale context (#95) | Not recognised | A context is current only if it answers the folder last asked about, and that folder is where the terminal is now. Else the new tab waits for a probe, at most `placement_wait` (250 ms). | Comparing path strings only: wrong after a link is re-pointed. Clearing the context at each `cd`: the tab's branch label would blink. |
| A late answer for a folder already left | Stored; can adopt or offer | Dropped: the answer for the new folder is on its way. | A quick `cd a; cd b` can rename the window's workspace to `a`. |
| What the host sends | Only a changed context | Also an equal context when the folder changed. One message per `cd`; the model ignores an equal one, so no view is sent. | Every new tab after a `cd` inside a repo would wait for a probe. |
| Where "asked" and "answered" live | – | `ContextLookups` in the router, around the service. The model keeps only the context. | In the model: about 45 call sites change to store what only the router uses. |
| A second locate for a symlinked start folder | Two for every terminal | One for a plain folder. Two when the shell reports a symlinked name for it; the second starts no `git`. | Skipping it would trust `C` unchecked. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh context-cwd`, then `cd ~/Solutions/jetty-context-cwd` or use
  absolute paths. Never the EnterWorktree tool (it stops for a permission prompt). Never commit on `main`.
- **links-hover and crash-notice land first.** If either has not, stop and say so.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). A full gate can
  take an hour here: between a task's commits, the touched crates' tests, clippy, fmt and doc are enough. The full gate
  runs at each task's end and in `land.sh`.
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate, staged by path, each with `Refs #N`.
- No `unwrap`/`expect` outside tests (documented invariants excepted). No sleeps as synchronisation in tests. The router
  makes no filesystem call but the `/proc` reads named here. No `#[cfg]` in core or router logic.
- A test file near 400 lines is split before this plan adds to it. Inline tests of `lifecycle.rs`, `launch.rs` and
  `test_support.rs` gain nothing: new tests go in the new files named below.
- **In flight beside this:** one engine or UI session (chrome-colours, overview-polish, names-text, frame-allocs or
  x11-keys). Shared files could be `crates/jetty-platform/src/lib.rs`, ADR-0038 and `docs/user/workspaces.md`: keep edits
  additive and rebase before landing. workspace-moves and router-lock follow in this lane.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it here at the end as "## Ledger of rulings".

## Review Focus

1. **A nested shell, `sudo -s` or `distrobox` in another repo.** Its tab shows the repo it reported, not its parent
   shell's. Pinned by `a_shell_in_another_folder_does_not_lend_its_repo` and `canonical_is_sent_only_for_the_shell_in_front`.
2. **`cd` inside one repo, then New Tab at once.** Still placed with no wait once the answer is in. Pinned by
   `a_cd_inside_a_repo_is_answered_though_the_context_is_equal`.
3. **`/srv/current` re-pointed by a deploy while the shell sits in it.** Pinned by `a_re_pointed_link_is_followed`.
4. **A program that prints prompts or OSC 7 in a loop.** One `/proc` read per event for the context, and no repeat request for
   one folder. Pinned by `the_same_folder_is_asked_about_once` and `a_changed_folder_is_read_once`.
5. **A dead mount under the shell, then new tabs elsewhere.** Other repos keep updating. Pinned by
   `a_dead_mount_behind_symlinks_costs_one_deadline`.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Confirm the order: `test -f crates/jetty-platform/src/probe.rs`,
      `grep -n 'fn run_walk\|fn step' crates/jetty-platform/src/probe*.rs crates/jetty-platform/src/probe/*.rs`, and
      `git log --oneline main | grep -i 'crash protection'`. Run `scripts/check.sh`; stop if it is not green. Record its
      counts, and `cargo test -p jetty-context` per test binary.
- [ ] `git log --oneline 9d1090dc..main -- crates/jetty-context crates/jetty-platform/src/unix/procfs.rs
      crates/jetty-platform/src/probe* crates/jetty-core/src/context.rs crates/jetty-core/src/ports.rs
      crates/jetty-server/src/router.rs crates/jetty-server/src/router crates/jetty-term/src/ports docs/adr/0028* docs/adr/0038*`.
      Read each diff and adjust the tasks with a ruling. Known: saved-state edits `apply`'s `SpawnTerminal` arms and adds
      `router/test_support/logs.rs`; crash-notice edits `router.rs` and `router/attach.rs`.
- [ ] Re-locate what this plan cites, and record it:
      - `git grep -n 'known_cwd\|io_cwd\|observe_cwds\|locate_terminal\|known_context\|context\.\(locate\|refresh\|forget\)' -- crates/jetty-server/src`
      - `git grep -n 'impl Context\(Service\|Sink\|Spawner\|Provider\) for\|RouterMsg::Context' -- crates apps tools`
      - `git grep -n 'impl TerminalIo for' -- crates apps tools`
      - `git grep -n 'git_entries_between\|walk_start\|walk_at_discovery\|fn probe_as' -- crates/jetty-context/src`

## Task 1: The oversized test files are split (#649)

- **Files:** `crates/jetty-context/src/host/tests.rs` becomes the module root of `host/tests/{support,locate,unknown,
  refresh,poll,stop,panics}.rs`. `tests/fake_git.rs` becomes `tests/fake_git_{wrapper,failures,reftable,head}.rs`, its
  helpers in `tests/common/fake.rs`.
- **Requirement:** a pure move. No test's name or body changes; only `use` lines, visibility and module paths. Each file
  stays under 400 lines. Seven host files, not the issue's four, because four would pass the limit again.
  - `support`: `Fake`, the sinks, `Rig`, `Setup`, `fact`, `ctx`, `term`, the file helpers, `provider`, `retry`,
    `quiet_sink`, `host_with_located_terminal`.
  - `unknown`: the retry and unknown tests. `stop`: the `drop_*` tests. `panics`: the panic, lost-send and log tests.
  - `wrapper`: what git is run with, one child at a time, the output cap. `failures`: hung, crashing, garbage,
    unexecutable, not a repo, fails once. `head`: the newline git dir, the FIFO and the non-regular `HEAD`.
    The comment on `tests/missing_git.rs` goes with `failures`.
- [ ] Record the sorted test names before and after: `cargo test -p jetty-context -- --list`. Stripped of module paths, the
      lists must be equal (`diff` prints nothing). Two commits:
      `test(jetty-context): the context host's tests are split by what they pin` and
      `test(jetty-context): the fake git tests are split by scenario family` (`Refs #649`).

## Task 2: A request carries a folder, and every answer names it (#651, #95)

One compile unit: the port, its host, its provider's signature and the router's calls. The router still sends what it
sends today.

- **Files:** `crates/jetty-core/src/context.rs`, `ports.rs`, `lib.rs` (re-exports); `crates/jetty-context/src/host.rs`,
  `git.rs` (signature only) and their tests; `crates/jetty-server/src/config.rs`, `router.rs` (the message),
  `router/context.rs`, `router/workspaces.rs`, `router/panics.rs`, and every test double Task 0 listed.
- **Interfaces (produces), in `jetty_core`:**
  - `pub struct ContextFolder { pub logical: String, pub canonical: Option<String> }` (`Clone, Debug, PartialEq, Eq, Hash`):
    `pub fn as_given(logical: String) -> Self`; `pub fn canonical(path: String) -> Self` (both the same);
    `pub fn is_covered_by(&self, asked: &Self) -> bool`: the logical folders are equal, and `self.canonical` is `None` or
    equals `asked.canonical`.
  - `pub struct ContextAnswer { pub key: ContextKey, pub folder: ContextFolder, pub ctx: TerminalContext }`.
  - `ContextService::locate(&self, key, folder: ContextFolder)`; `ContextSink::context(&self, answer: ContextAnswer)`;
    `ContextProvider::resolve(&mut self, folder: &ContextFolder)`. `RouterMsg::Context(ContextAnswer)`.
- **Requirement, host:** it tracks and compares whole folders. An answer's `folder` is the one the request gave.
  - Known: sent when the context changed *or* the folder did. A refresh in the same folder with an equal context still
    sends nothing.
  - Unknown in a new folder: the empty context is sent whenever anything was sent before, even if that was empty too (today
    only if it was not). With nothing ever sent, still nothing: an empty first answer would make the first real one look
    like a move and offer it.
  - A lost send leaves the record as it was, as today.
- **Tests.** `context.rs`: `a_folder_is_covered_only_by_the_same_place`: (`/a`, none) by (`/a`, `/x`) yes; (`/a`, `/y`) by
  (`/a`, `/x`) no; (`/a`, `/x`) by (`/a`, none) no; (`/b`, `/x`) by (`/a`, `/x`) no.
  `host/tests/locate.rs`, with `Setup` and `Rig`:
  - `a_cd_inside_a_repo_is_answered_though_the_context_is_equal`: folders `a` and `b` with one fact (extend `Fake` with a
    shared fact). Locate `a`, then `b`: two answers, the second naming `b`. Locate `b` again: nothing (the `barrier`).
    Break: send on a changed context only.
  - `two_moves_in_one_drain_are_answered_for_the_last`: `apply` both on a `Host`, then `resolve_all`: one answer, for `b`.
  - `host/tests/unknown.rs`, `an_unknown_folder_after_an_empty_context_is_still_answered`: `a` known with no fact, `b`
    unknown: an empty answer naming `b`, once over two retries. Break: today's `is_none_or(… == empty)`.
  - `unknown_on_first_lookup_sends_nothing_then_the_fact` stays green unchanged.
- [ ] Red, implement, breaks, full gate. Commit
      `refactor(jetty-core): a context request carries its folder and the answer names it` (`Refs #651`, `Refs #95`).

## Task 3: The git provider works in the canonical folder (#651)

- **Files:** create `crates/jetty-context/src/git/walk.rs` (pure move first: `Stamp`, `GitEntry`, `RACY_WINDOW`,
  `walk_at_discovery`, `walk_start`, `stamp`, `git_entries_between`) and `git/folder.rs`; modify `git.rs` and its module
  doc, `git/mount_tests.rs`, `host/symlink_tests.rs` (its doc), `tests/git_canonical.rs`.
- **Interfaces:** in `git/folder.rs`, `impl GitProvider { fn settle(&mut self, folder: &ContextFolder) ->
  Result<(String, PathKind), ContextRetry> }`:
  1. No canonical: `(logical, AsGiven)`. Equal text: `(canonical, Canonical)`, with no call.
  2. `stat(canonical)` as a canonical probe keyed by it. No answer: `Err(retry)`. Not there: `(logical, AsGiven)`.
  3. `stat(logical)` as a given probe keyed by it. No answer: `Err(retry)`. Same device and inode:
     `(canonical, Canonical)`. Else, or not there: `(logical, AsGiven)`.
- **Requirement:**
  - `resolve` settles first; the cache, the back-off, `git -C` and every probe then use the settled path. The folder check
    uses the settled kind. Step 3 always follows step 2, never in one call: a stall on `logical` must not take
    `canonical`'s mount.
  - `git_entries_between` and `walk_at_discovery` take `step: &mut dyn FnMut(&str) -> Result<(), ProbeError>`, called
    before each folder's `.git` is touched; both run in `run_walk`. A canonical folder is not canonicalized again.
- **Tests**, real git, `tests/git_canonical.rs` (helpers `repo_with_commit`, `counting_git`, `canon`):
  - `a_folder_and_its_symlink_share_one_discovery`: `{link/repo/sub, real/repo/sub}`, then the canonical folder alone: the
    same repo, and `git` ran once. Break: key the cache by `logical`.
  - `a_shell_in_another_folder_does_not_lend_its_repo`: `logical` in repo `a`, `canonical` in repo `b` → `a`. The same with
    `logical` through a symlink, and with `logical` in no repo → none. Break: skip step 3.
  - `a_re_pointed_link_is_followed`: `{current, r1}` gives `r1`'s repo; point `current` at `r2`; the same folder again
    gives `r2`'s. Break: remember the first verdict.
  - `a_canonical_folder_that_is_gone_falls_back`: `canonical` removed, `logical` a repo → the repo. Both gone → `Ok(None)`.
- **Tests**, `git/mount_tests.rs`, with `guard_over`, `provider_on`, `stall_probes_under`, on a temp folder holding
  `target/p1`, `target/p2`, `link → target` and `here/r`, mounts `/` and `target`:
  - `a_dead_mount_behind_symlinks_costs_one_deadline`: stall `target`; `{link/p1, target/p1}` is unknown, `stuck_probes()`
    is 1; `{link/p2, target/p2}` is unknown and it is still 1; a probe on `here/r` runs. Break: settle as `AsGiven`.
  - `a_stuck_reported_folder_takes_no_mount`: `canonical` = `here/r` answers, `logical` = `link/p1` stalls (stall `link`):
    unknown, and a probe elsewhere on `/` runs. Break: run step 3 as canonical.
  - `the_walk_names_each_folder_before_it_looks`: call `git_entries_between` with a `step` that records, over a folder three
    levels under its root with a `.git` at the middle one: the order, and with a `step` that refuses the middle level the
    result is that error. Break: step after the `symlink_metadata`.
  - `a_stuck_folder_reached_through_a_symlink_leaves_the_other_mounts_alone` (`symlink_tests.rs`) stays green with
    `ContextFolder::as_given`.
- [ ] Commit the move: `refactor(jetty-context): the .git walk has its own file`. Then red, implement, breaks, full gate:
      `fix(jetty-context): a dead mount behind a symlinked folder costs one deadline` (`Refs #651`).

## Task 4: The folder read never waits on a mount, and says if its text is canonical (#651)

- **Files:** `crates/jetty-platform/src/unix/procfs.rs`, `lib.rs`; `crates/jetty-term/src/ports/spawn.rs`;
  `crates/jetty-pty/src/io.rs`, `testing/terminal.rs`; new `crates/jetty-platform/src/unix/procfs/cwd_tests.rs` (move the
  `proc_cwd` tests there first: `procfs.rs` is past 500 lines).
- **Interfaces:**
  - `proc_cwd`: for a ` (deleted)` text, `statx` on `cwd` with `AtFlags::STATX_DONT_SYNC` and `StatxFlags::NLINK` in place
    of `statat`. Its doc says why.
  - `pub fn shares_mounts(pid: u32) -> bool` (Linux): `/proc/<pid>/ns/mnt` and our own name one namespace. False when either
    cannot be read.
  - `TerminalIo::cwd_is_canonical(&self) -> bool { false }`, a default method: "whether the path `cwd` gives, read in this
    process, names that same folder with no symlink on the way. Cheap; does not block." jetty-pty: not exited, and
    `shares_mounts`. The scripted terminal: true, with `TerminalScript::set_cwd_canonical(bool)`.
- **Tests:** the existing `proc_cwd` tests stay. `shares_mounts_is_true_for_a_child_and_false_for_no_process` (our pid, the
  `sleep` child, `u32::MAX`). `cwd_is_canonical_is_false_once_the_program_ended` (jetty-pty, beside the tests that end a
  child). Another namespace needs user namespaces, which the gate cannot expect: check by hand with
  `unshare -rm sleep 60 &` and record both links.
- [ ] Re-check the hang by hand, in `unshare -rm` with a small FUSE server that answers `INIT`, `LOOKUP` and the mount's
      first `GETATTR` with zero cache times, then stops: a child started in `x (deleted)` there, `proc_cwd` of it returns.
      Break: `statat` hangs. Record it, with NFS as NOT MEASURED.
- [ ] Full gate. Commits `fix(jetty-platform): reading a terminal's folder never waits on a dead mount` and
      `feat(jetty-term): a terminal says whether its folder's path is canonical` (`Refs #651`).

## Task 5: The router reads once, asks once, and knows when a context is current (#95, #97, #651)

- **Files:** create `crates/jetty-server/src/router/folders.rs` with `folders/tests.rs`, and
  `router/context/lookups.rs` with its tests; modify `router.rs` (the folder functions at its end move to `folders.rs`;
  the `context` field's type), `router/context.rs`, `router/launch.rs`, `router/workspaces.rs`, `router/terminals.rs`
  (accessors), `router/paced_refresh/tests/context.rs`, `router/workspaces/placement_tests.rs` (its recording service
  moves to `router/test_support/context.rs`), `tests/context.rs`, `tests/auto_workspace.rs`, `tests/common/context.rs`.
- **Interfaces:**
  - `lookups.rs`: `pub(super) struct ContextLookups`, around `Box<dyn ContextService>`, with per terminal the folder last
    asked and whether it was answered.
    - `locate(&mut self, t, folder) -> bool`: false, and nothing sent, when `folder.is_covered_by(asked)`.
    - `answered(&mut self, t, &folder) -> bool`: false when `folder` is not the one asked: the caller drops the answer.
    - `is_current(&self, t, &folder) -> bool`: answered, and `folder.is_covered_by(asked)`.
    - `probe(&self, id, folder)`, `refresh(&self, t)`, `forget(&mut self, t)` (drops the record).
  - `folders.rs`: `fn folder_of(&self, t) -> Option<ContextFolder>` follows "The rule, case by case" with one `cwd()` call.
    `fn follow_folder(&mut self, t) -> bool` reads once, records it in the model when the shell reports none (and marks
    the layouts changed, as `observe_cwds` does), asks when it is new, and returns whether it asked.
- **Requirement:**
  - Every place that reads or asks goes through `follow_folder`: the polls (only terminals with no report, as today), a
    report that `set_cwd` took, a spawn, an adoption (the agent host is then told the model's folder, not a second read),
    and the "note their folders now" callers.
  - A prompt, with the shell in front or no report: `follow_folder`, and `refresh` only if it did not ask. With a program
    in front: `refresh` only.
  - `launch_cwd` returns a `ContextFolder`. For `FromTerminal` the tab's folder and the question "is the context current?"
    come from one `folder_of`. `known_context` is the stored context only when `is_current`. Else the probe carries that
    folder. A pending tab keeps the logical path.
  - `on_context` drops a terminal's answer when `answered` is false, before the model, the views, adoption and the offer.
- **Tests**, `folders/tests.rs` on `RouterHarness` (`h.terminal(t)` is the script; `set_cwd`, `set_foreground`,
  `cwd_reads`), the recording service in the config, answers sent as `RouterMsg::Context`:
  - `a_new_terminal_is_asked_about_once`: start in `/p` with `cwd()` `/p`; then OSC 7 `/p`; then a prompt: one `locate`,
    one `refresh`. Break: ask whenever `set_cwd` is true.
  - `the_same_folder_is_asked_about_once`: 50 OSC 7 reports of one new folder and 50 prompts: one `locate`.
  - `a_report_carries_both_folders`: report `/l/p` with `cwd()` `/m/p`: `{/l/p, /m/p}`. The tab title stays `p` from `L`,
    and a split of it starts in `/l/p`.
  - `canonical_is_sent_only_for_the_shell_in_front`: `set_foreground(Some(shell + 1))`, report `/b`: `{/b, none}`. With
    `set_cwd_canonical(false)`, none for a reported and for an observed folder. With `cwd()` `None`, the last known folder.
  - `a_changed_folder_is_read_once`: `set_cwd("/q")`, then one direct `follow_folder` call: `cwd_reads` grows by one (views
    and titles read it too, so do not count across a whole turn), and one `locate` names `/q`. A second call asks nothing.
    Break: ask through `known_cwd`.
  - `an_answer_for_a_folder_already_left_changes_nothing`: auto on, a lone terminal, reports `/a` then `/b`; the answer for
    `/a` (repo a) changes neither the workspace's name nor its repo; `/b`'s does. Break: drop the check.
  - `lookups.rs`: `a_closed_terminal_is_forgotten` (the same id asks again), `a_new_question_is_not_current_until_answered`.
- **Tests**, `tests/auto_workspace.rs`, from `rig` and `adopted_window` with a split, as
  `new_tab_in_a_terminals_folder_with_known_context_is_placed_at_once` (which must stay green) builds it:
  - `a_new_tab_is_not_placed_by_the_folder_its_terminal_left`: `rig.gate.close()`, the source terminal reports `b`, New Tab
    from it: the tab is in `b`'s workspace. Again with no report, only `set_cwd(b)`. Break: today's `known_context`.
  - With probes unanswered (`rig(false)`), the first case falls back to the window's workspace after the wait, with no jump.
- [ ] The helper `answer` in `paced_refresh/tests/context.rs` must first ask for a folder through `h.r.context`, or its
      answers are dropped. Change the helper, not the assertions.
- [ ] Commit the move: `refactor(jetty-server): the router's folder reads have their own file`. Then red, implement, breaks,
      full gate: `fix(jetty-server): a terminal's folder is read and asked about once` (`Refs #97`, `Refs #651`) and
      `fix(jetty-server): a new tab is not placed by the context of a folder its terminal left` (`Refs #95`).

## Task 6: The records, and the cost

- [ ] **ADR-0028**, in place, status `; revised <date> (#651, #95, #96)`, each change quoted in `## Revisions`:
      - "Filesystem probes have a deadline": the canonical paths now include the shell's folder once checked, and each level
        of the `.git` walk. What still refuses only its path: a folder with no canonical one, and the program.
      - D3: the polls (500 ms shown, 2 s hidden), one read per start, report and prompt, and who reads.
      - D7: "whose context is known" becomes "whose context answers the folder it is in now".
      - "One context thread": a request carries both folders; an answer names its folder; a late one is dropped.
      - Consequences: the "Terminals of detached workspaces …" bullet goes. "The router locates a terminal after …" names
        `follow_folder`.
      - Alternatives considered: trust `/proc` unchecked; resolve the logical folder step by step with `run_walk` instead
        (it finds the mount too, but reads every symlink on every lookup, and the owner chose `/proc`); read `/proc` on the
        context thread.
- [ ] **ADR-0038**: `shares_mounts` in the `/proc` list, and what a port without it loses. The module docs of `git.rs`,
      `host.rs`, `probe.rs` and `router/context.rs` where they say the shell's folder never takes a mount.
      `docs/user/workspaces.md`, "A folder on an unresponsive network mount": one clause, that other folders on that mount
      are then skipped without a wait.
- [ ] **Idle cost:** `cargo run --release -p jetty-drainbench -- --idle 30 --services --terminals 30 --cwd <a repository>`,
      three runs on this branch and three at `git merge-base main HEAD`. Expected: no difference in the router's and the
      context thread's CPU, since no timer was added. Put both in the ledger; on a busy machine write NOT MEASURED.
- [ ] Full gate. Commit `docs(adr): context is looked up in the shell's canonical folder, and answers name their folder`
      (`Refs #651`, `Refs #95`).

## Task 7: Close the plan

- [ ] **Follow-ups.** Before landing, do those the work turned up that are closely related (these issues, the files changed
      here, what the reviews found in them), need no owner decision and take half a day or less. Defer only what needs an
      owner ruling, a hand check, an upstream post or a new design, what another wave-3 session covers, or what is larger.
      File each deferred item as an issue and recommend it. Known candidates:
      - Do: `host.rs` is past 600 lines; split the handle and spawner from the thread (`host/handle.rs`), a pure move.
      - File, needs a design: a folder reported by a nested shell stays the terminal's folder after that shell ends, if the
        outer shell reports none (`Cwd::Reported` is never replaced by an observation).
      - Leave: #581 (router.rs along its dispatch), #263 (ssh-paths), #97's measurements.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Run Task 0's `git log` from the old base and re-read anything
      that touched these files. Rebuild.
- [ ] **Gate:** `scripts/check.sh` green, every count recorded.
- [ ] Write "## Ledger of rulings" here and commit it (`docs(plans): the context folder plan's ledger of rulings`).
- [ ] **Land:** `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] **Issues:**
      - `gh issue close 651 --comment "Landed in <sha>: the lookup probes the shell's canonical folder, checked against the reported one; a dead mount behind a symlink costs one deadline."`
      - `gh issue close 95 --comment "Landed in <sha>: a new tab uses its source terminal's context only when it answers the folder the terminal is in now; otherwise it waits for a lookup."`
      - `gh issue close 649 --comment "Landed in <sha>: both files are split, no test changed."`
      - Comment on #97: its redundant-locates item landed in `<sha>`, with the counts; what is left is the measurements, the
        per-frame item (frame-allocs) and the negative cache.
      - Comment on #96: the detached-workspaces item was done in 21fbc19c, with its idle cost; what is left is the rest.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`: the case table goes to `router/folders.rs`'s module
      doc and `git/folder.rs`, the decisions to ADR-0028. `git grep -n 2026-12-15-context-cwd`, de-link, delete the file,
      name the sha of its last version in the commit, and land that.
- [ ] **Clean up:** remove the worktree and the `plan/context-cwd` branch. Report the ledger, the counts and the issues filed.

## Ledger of rulings

Where a ruling differs from the text above, the ruling is what was built.

| Ruling | Reason | Cost if wrong |
|---|---|---|
| The provider does not compare device and inode. It looks at `C` first, then resolves `L` and looks up where it leads now, also with no `C`. Nothing is cached under a link's name. | A bind mount shares device and inode but has other parents: it gave a wrong repo (measured). A re-pointed link kept its old repo once its name was cached (Review Focus 3). | One more probe per lookup of a folder with no `C`. On a dead mount such a folder costs a deadline of its own, also when cached, where the cached `HEAD` read took the mount before. |
| The host owes an answer whenever a request names another folder than the last one, and sends it even if it equals the last answer. | The router drops late answers and skips repeated requests; `b`, then `a` again in one drain, was never answered. | One ignored message per such return. |
| An unknown lookup for the same place keeps the last context, and sends it again only if an answer is owed. "The same place": equal logical paths, canonical ones equal or not both known. | "`C` stuck: the last context stays." Clearing would blink the label and could offer a move into the repo the terminal never left. | A link re-pointed in that window shows the old repo until the mount answers. |
| A prompt with a program in front only refreshes, also when the terminal reports no folder. | An existing test pins that such prompts read nothing; the polls and New Tab look at the folder anyway. | A label up to one poll late, as before. |
| A start tells the agent host the folder asked for, as before; only an adoption tells the model's. | For a default start, the home folder in place of none could end the Claude monitor's search. | None new. |
| A new tab whose source terminal's context is not current asks about that terminal too. | A shell with OSC 7 but no prompt marks could stay "not current". | One more request. |
| A shell in a deleted folder is not asked about again. | `{L, none}` is covered by `{L, L}`. | A label for a folder that is gone, as before. |
| Resolving `L` one name at a time when there is no `C` is filed, not done. | It moves `jetty-preview`'s resolver to a shared crate and revises a recorded alternative: the owner's call. | The deadline per folder in the first row, until then. |

**Counts.** Full gate: 7202 passed, 0 failed at the start (5d682c86); 7249 passed, 0 failed at 61770285. Locates per new
terminal in a plain folder whose shell reports it: 2 before, 1 after.

**Checked by hand.** Dead FUSE mount: the old `stat` hung until the server was killed, `statx` returned in about 130 µs and
sent nothing. `unshare -rm sleep`: another mount namespace, `shares_mounts` false. NFS: NOT MEASURED.

**Idle cost** (30 terminals, 30 s, three runs each, alternating, load 6 to 18): router 33.7, 26.0, 28.5 ms before and 31.4,
32.7, 31.0 ms after; context thread 1.7, 1.4, 1.2 and 1.4, 1.5, 0.9 ms; the process 0.10 to 0.13% and 0.11 to 0.12% of one
core. A look now also reads two namespace links.
