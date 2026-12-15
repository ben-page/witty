# Agent Port Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none left unsettled. Two changes a user sees are settled here; overrule before Task 7 if unwanted:
- Add refuses a settings file that is read-only, or that another user owns, with a notice (m34, m25).
- A Never that cannot be saved shows a notice (m31).

**Goal:** The agent port answers "where is this file?" itself (#283). The Claude Code monitor stops listing up to 1,024
folders, and `claude/monitor.rs` splits by job. The jetty-agents items of #107 are done: m23, m24, m25, m30, m31, m34,
m37, m39 and the conformance-suite gaps.

**Architecture:**
- jetty-core: the port gains `AgentOutput::Find { root, file_name }`, answered by `AgentInput::Found { root, file_name,
  paths }`. `Detection::is_local` names the detections that earn read rights. The conformance suite holds monitors to
  the new request and feeds them harder garbage.
- jetty-platform: `child_folders_holding` lists one folder once and checks each child folder for the file. Child
  folders are opened `O_DIRECTORY | O_NOFOLLOW`. `owned_by_us` gives a file's owner check.
- jetty-agents:
  - The host answers `Find` inside the adapter's file roots. `Read` of a folder now answers `FileMissing`, because
    nothing lists folders any more.
  - The monitor asks one `Find` and splits into `follow`, `locate`, `hook` and `paths` modules.
  - The host keeps a monitor across changes between local detections.
  - The settings write refuses foreign or read-only files. A failed Never save gives a notice.
- jetty-server: one log field (m39).

**Tech Stack:** Rust 1.100, edition 2024. `rustix` (`fs` feature, already a jetty-platform dependency). No new dependency.

**Spec:** the issues, paraphrased.
- #283: the port has no existence probe, so the monitor runs a four-state search (`Search::{Encoded, Projects, Dirs}`)
  over up to 1,024 folders, repeated every 30 s for a long cwd. Direction: `AgentOutput::Find { root, file_name }`,
  answered by the host inside the adapter's file roots. Then cut the search and the path helpers out of `monitor.rs`.
  "A port change extends the conformance suite in the same change (standards §1.3)." This supersedes #107 m22 and m28.
- #107, open per its 2026-12-14 comments:
  - m23: re-following the same `claude` pid resets the pidfile edge trigger. Keep the last followed pid across
    unfollow.
  - m24: a monitor restart on a detection change emits `ActivityReset`.
  - m25: the atomic rename keeps the file mode, not the owner.
  - m30: `not_now` has no observable effect beyond the pending ask.
  - m31: a failed `Never` save is only logged; show a notice.
  - m34: behaviour with a read-only (0444) settings file is unstated and untested.
  - m37: the host test "served within 2 s" may flake under load.
  - m39: the bad `Launch.agent` debug log omits the id.
  - Tests:
    - conformance garbage lacks `Foreground(Some)` and large payloads;
    - the id round-trip doc overstates (it can't fail by construction);
    - duplicate detection sees only kept entries;
    - the `ChattyMonitor` inline path.

**Binding:** `docs/engineering/standards.md` §1.3 (conformance suites, file size), §1.5, §2, §3. ADR-0019 (revised by
Task 4), ADR-0004.

## Already done (close or trim at landing)

- m12: `AgentView` is `WireName`/`WireText`-typed (`jetty-protocol/src/messages/views.rs:184-193`), and so is
  `ConsentView.agent_name` (`:237`). `WorkspaceView.terminals` is a `WireVec<_, MAX_WORKSPACE_TERMINALS>` (`:42`).
  The router cuts at `router/agents.rs:24-48`.
- m14: `ProcFs::identity` reads `comm`, `cmdline`, `stat` and `exe` through one opened `<root>/<pid>` folder
  (`jetty-platform/src/unix/procfs.rs:170-188`).
- m20: `wc -l crates/jetty-server/src/router.rs` gives 559, below the 668 the item measured. Any further split is
  jetty-server's.
- m36: the hook client installs a silent panic hook (`apps/server/src/main.rs:118-119`).
- "Duplicate detection sees only kept entries" is the stated rule of `ActivityLog::apply`
  (`jetty-core/src/activity.rs:117-119`). Every re-read of a source follows an `ActivityReset`: a session switch, a
  `FileReset`, or a replaced monitor. A duplicate start therefore comes only from a hook and the transcript reporting
  one command moments apart. No change.
- m22 and m28 go with #283 (Tasks 3-4).
- Left for another batch: #107's "Task 11" (one `Resize` per panel toggle, jetty-ui). Task 9 files it as its own issue.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| Find's shape | The monitor lists folders through `Read` (`monitor.rs:57-70, 297-348`) | `Find { root, file_name }` gives `Found { root, file_name, paths }`. `paths` are the regular files named `file_name` in folders directly inside `root`: sorted, at most `MAX_FOUND` = 8, empty for none or a refused request. Claude's layout is one level deep, and the echo lets a monitor match an answer to its request. | Recursive depth: an unbounded walk on the host thread. One path only: no way to prefer the encoded folder. |
| Find's bounds and safety | 1,024 listings of up to 4 MiB each | One listing of `root`, opened like a `Read` (no symlink in the last component). At most `MAX_FIND_ENTRIES` = 16,384 entries are examined. Each child is opened `O_DIRECTORY \| O_NOFOLLOW`, and the file is checked by `statat(.., AT_SYMLINK_NOFOLLOW)` as a regular file, so a symlinked child or file is never followed and a FIFO is never opened. | Following child symlinks lets a link under `projects/` point the watch anywhere the lexical check passes. |
| Folder reads | `Read` of a folder lists it (`files.rs:117-136`) | It answers `FileMissing`. `utf8_entry_names` is deleted. Find replaced the only user, and m28 goes with the code. | Dead, security-sensitive host code kept, tested and documented. |
| Which match is watched | – | The encoded folder's match, else the first sorted. With none, the encoded target is watched until it appears. If the cwd cannot be encoded, `Find` runs again after `RETRY_READS` (15) pidfile reads. That is today's fallback. | – |
| m24 | Any detection change restarts the monitor and resets the activity (`host.rs:569-571, 594-597`) | The same adapter keeps its monitor unless the change gains read rights (`!old.is_local() && new.is_local()`). A kept monitor that changes to `ByProcess` still runs the consent offer. `Detection::is_local` (`ByProfile`, `ByProcess`, `ByHook`) becomes the port's statement of read rights, and the monitor's `reads_allowed` uses it. | Hook-first then process detection (`claude/mod.rs:183-187` order) clears and replays the panel for no change in what the monitor may do. |
| m23 | `follow` resets `pidfile_session` for any process (`monitor.rs:149-174`) | `last_followed: Option<(pid, start_ticks)>` survives `unfollow`. The same process again keeps `pidfile_session`, and any other process resets it. | A stale pidfile undoes a newer session that a hook reported. |
| m25 | Rename over any file (`settings_write.rs:129`), so ownership silently becomes ours | Refuse a file whose owner is not us: `WriteError::NotOurs`, "{path} belongs to another user; Jetty did not change it". Keeping the group is a closing follow-up. | Silently taking over an admin- or root-owned settings file. |
| m34 | A 0444 file is replaced and stays 0444 | Refuse a file without the owner write bit: `WriteError::ReadOnly`, "{path} is read-only; Jetty did not change it". The existing failed-Add path tells the user and asks again next time. | Writing through an explicit "do not change" signal. |
| m30 | `not_now` set (`consent.rs:23, 77-80`) | Delete it. `asked` already makes any answer last for the run. A Not now can never be followed by `add_failed`, because an Add needs a pending question. | Dead state kept in step. |
| m31 | `remember` logs a failed save (`consent.rs:61-74`) | `remember` returns the `StoreError`. A failed Never sends `AgentEvent::Notice("Could not save your answer for {name}; Jetty may ask again after the server restarts: {e}")`. A failed save of Added stays a log: the hooks are in the file, so nothing is asked again. | The user is asked again after a restart with no reason given. |
| m37 | 30 s line timeout, 5 s wall-clock wait (`tests/host.rs:976-1029`) | A 10 min line timeout with the suite's `WAIT`. Then assert that the silent peer is still open, which proves concurrency without a tight bound. | A flake under load. |
| Conformance | – | The id must be the same on every call (`Flaw::UnsteadyId`) instead of the round trip. New flaws `ChattyStart` (Activity among `monitor()`'s first outputs: the "inline path") and `BadFind`. Garbage gains `Foreground(Some)`, every sample's foreground, 1 MiB payloads, and `Found`. Each request a monitor makes is answered with garbage, at most 64 answers. | – |
| File layout | `agent.rs` 459, `conformance.rs` 645, `monitor.rs` 1,002, `tests/host.rs` 2,668 lines | Pure moves first (Task 1, Task 3 step 1), so that no file over ~400 lines grows. | – |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh agent-port`, then `cd ~/Solutions/jetty-agent-port` or use
  absolute paths. Never the EnterWorktree tool: it stops for a permission prompt. Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0"). It takes up to
  an hour on this shared machine. Between commits, running the touched crates' tests, clippy, fmt and doc is enough,
  as long as the full gate runs at each task's end and in `land.sh`. Show each new test failing once against the break
  its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-core`, `jetty-platform`, `jetty-agents`, `jetty-server`, `adr`,
  `docs`, `plans`). Stage by path. Each commit carries `Refs #283` or `Refs #107`.
- Standards:
  - no `unwrap`/`expect` outside tests;
  - no sleep as synchronisation;
  - every `std::os::unix`/`rustix` call stays in jetty-platform;
  - every new item has rustdoc.
- Shared files take additive edits only:
  - `crates/jetty-platform/src/lib.rs`: one `pub use unix::find::…` line, plus `owned_by_us` added to (and
    `utf8_entry_names` removed from) the `unix::files` list;
  - `crates/jetty-platform/src/unix.rs`: one `mod find;` line;
  - `crates/jetty-server/src/router/launch.rs` belongs to upgrade-edges: one log field and a test module.
- **Untouched.** Each of these prints nothing at every task:
  - `git diff main...HEAD -- apps crates/jetty-protocol crates/jetty-ui crates/jetty-config crates/jetty-context
    crates/jetty-term crates/jetty-vt tools crates/jetty-platform/src/x11 crates/jetty-platform/src/open.rs
    crates/jetty-platform/src/unix/procfs.rs crates/jetty-core/src/links.rs crates/jetty-core/src/activity.rs`;
  - `git diff --stat main...HEAD -- crates/jetty-server` names only `src/router/launch.rs`.
- Keep a ledger of rulings: each deviation, its reason, and its cost if wrong. At the end, write it into this file as
  "## Ledger of rulings" and report it.

## Review Focus

1. **A `projects/` folder with thousands of project folders.** Find stops at 16,384 entries. A transcript past the
   cap is then reached only through the encoded target's watch. Pinned by `child_folders_stop_at_their_caps` (Task 2)
   and `found_nowhere_watches_the_encoded_target` (Task 4).
2. **A symlink or FIFO under `projects/`.** A symlinked child folder, a symlinked or FIFO `<id>.jsonl`, and a folder
   named `<id>.jsonl` are never found, and nothing waits. Pinned by `symlinks_fifos_and_folders_are_not_found`
   (Task 2).
3. **An answer that arrives late.** A `Found` for the session before a switch, or for another root, is ignored.
   Pinned by `a_stale_found_is_ignored` (Task 4).
4. **Hook first, process second.** The monitor and its activity stay, and the consent question is still asked once.
   Pinned by `a_hook_detected_agent_found_by_process_keeps_its_monitor` (Task 6).
5. **A slow filesystem under `projects/`.** Find runs on the host thread, like every `Read` today: its system calls
   are unbounded. NOT MEASURED. Find belongs in #469's reader thread, and Task 9 comments there.

---

## Task 0: Pre-flight

- [ ] Create the worktree and run `scripts/check.sh`; stop if it is not green. Record its counts and
      `cargo test -p jetty-agents -p jetty-core --lib --tests` per binary in the ledger.
- [ ] `git log --oneline f40bc55b..main -- crates/jetty-agents crates/jetty-core/src/agent.rs
      crates/jetty-core/src/agent crates/jetty-platform/src/unix/files.rs crates/jetty-platform/src/lib.rs
      crates/jetty-server/src/router/launch.rs docs/adr/0019-agent-adapters-and-consent.md docs/user/agents.md`.
      Read each diff and adjust the tasks with a ruling.
- [ ] Re-locate the cited lines and record them:
      - `grep -n 'enum Search\|MAX_SCAN_DIRS\|LISTING_MAX_BYTES\|RETRY_READS\|fn follow\|fn unfollow\|fn on_listing\|fn next_dir\|fn reads_allowed\|mod tests' crates/jetty-agents/src/claude/monitor.rs`
      - `grep -n 'fn detect\|fn start_monitor\|fn on_consent\|consent.offer' crates/jetty-agents/src/host.rs`
      - `grep -n 'not_now\|fn remember' crates/jetty-agents/src/host/consent.rs`
      - `grep -n 'fn read_original\|fn list\b\|utf8_entry_names' crates/jetty-agents/src/settings_write.rs crates/jetty-agents/src/files.rs`
      - `grep -n 'invalid agent id' crates/jetty-server/src/router/launch.rs`

## Task 1: Test files move out before they grow

- **Files:**
  - `crates/jetty-agents/tests/host.rs` becomes `tests/host/main.rs` plus one module per subject: support (fixture,
    stores, `FakeProcs`, the `Host` harness), scripted (`Scripted`, `EchoMonitor`), claude, consent, settings, hooks,
    detection, panics, roots and cuts.
  - `crates/jetty-agents/src/claude/monitor.rs`'s tests (from `:531`) become `src/claude/monitor/tests.rs` (helpers)
    plus `tests/{transcript,follow,trust,hooks}.rs`.
  - `crates/jetty-core/src/agent/conformance.rs`'s tests (from `:356`) become `agent/conformance/tests.rs`, and its
    JSON validator (`is_one_json_object`, `Json`) becomes `agent/conformance/json.rs`.
- **Requirement:** pure moves. Every file stays under ~400 lines. Test names, assertions and counts are unchanged; only
  `use` and `mod` lines change. `cargo test -p jetty-agents --test host` still names the binary `host`.
- [ ] Move. Run `cargo test -p jetty-agents` and `cargo test -p jetty-core --lib agent::`, and compare the counts with
      Task 0's. Then the untouched check and `scripts/check.sh`. Commits:
      `test(jetty-agents): the host and monitor tests split by subject` and
      `refactor(jetty-core): the conformance tests and JSON check get their own files` (both `Refs #283`).

## Task 2: jetty-platform finds a file in a folder's child folders, and tells a file's owner

- **Files:** Create `crates/jetty-platform/src/unix/find.rs`. Modify `src/unix.rs`, `src/lib.rs` and
  `src/unix/files.rs` (beside `mode_bits`, `:166`).
- **Interfaces (Produces):**
  - `pub fn child_folders_holding(dir: File, file_name: &str, max_entries: usize, max_found: usize) -> io::Result<ChildFolders>`
  - `pub struct ChildFolders { pub names: Vec<String>, pub cut: bool }`. `names` are the UTF-8 names of child folders
    of `dir` that hold a regular file `file_name`, sorted. `cut` means a cap stopped the search.
  - Rules:
    - `file_name` must be one component (not empty, no `/`, no NUL, not `.` or `..`), else `InvalidInput`;
    - at most `max_entries` entries of `dir` are read, streamed, never collected first;
    - each child is opened `openat(.., O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` and the file is
      `statat`'d with `AT_SYMLINK_NOFOLLOW`;
    - an entry that fails either step is skipped, not an error;
    - the search stops at `max_found` names.
  - `pub fn owned_by_us(meta: &std::fs::Metadata) -> bool`: the file's uid is our effective uid.
- **Tests (`find.rs`, `tempfile`; `files.rs`'s `mkfifo` and `within_5s` test helpers show the FIFO pattern):**
  - `the_child_folders_holding_the_file_are_found`: `a/x`, `b/y` and `c/x` give `["a", "c"]`, `cut == false`.
  - `symlinks_fifos_and_folders_are_not_found`, adversarial:
    - `x` directly in `dir` (not a child);
    - `l`, a symlink to a folder holding `x`;
    - `d/x`, a symlink to a regular file;
    - `f/x`, a FIFO, with the call inside `within_5s`;
    - `g/x`, a folder;
    - a non-UTF-8 child name holding `x`.

    The result is `[]`. Show it failing once with `O_NOFOLLOW` dropped (`l` is found).
  - `child_folders_stop_at_their_caps`: 10 children each holding `x`:
    - `max_entries` 4 gives at most 4 names and `cut`;
    - `max_found` 2 gives exactly 2 names and `cut`.
  - `a_file_name_that_is_not_one_component_is_refused`: `""`, `"a/b"`, `"."`, `".."` and `"a\0"` give `InvalidInput`.
  - `files.rs`, `our_files_are_ours`: a temp file is `owned_by_us`. `/` is not, skipped as root (the pattern of
    `another_users_leaf_folder_is_refused`).
- [ ] Write the tests and see them fail to compile. Implement. Run `cargo test -p jetty-platform --lib find`, then
      `owned`, with counts. Show the named break. Run the untouched check and `scripts/check.sh`. Commit:
      `feat(jetty-platform): find a file in a folder's child folders; tell whether a file is ours` (`Refs #283 #107`).

## Task 3: The port's Find, the host's answer, and the conformance suite

- **Files:**
  - jetty-core: create `crates/jetty-core/src/agent/messages.rs`; modify `agent.rs`, `agent/conformance.rs` and
    `agent/conformance/tests.rs`.
  - jetty-agents: create `crates/jetty-agents/src/files/find.rs`; modify `src/files.rs` (`mod find;`),
    `src/host/terminal.rs` (`act`, `:270-305`), `src/lib.rs` (host contract), `src/claude/monitor.rs` (a `Found` arm
    that ignores it) and `benches/replay.rs` (`act` answers `Find` from `std::fs::read_dir`, as its `read` lists
    folders, so the bench keeps replaying after Task 4).
  - Tests: `tests/host/scripted.rs` (`EchoMonitor`) and `tests/host/roots.rs`.
- **Step 1, pure move:** `AgentInput`, `AgentOutput`, `ActivityEvent` and `CommandOutcome` move to
  `agent/messages.rs`, re-exported by `agent.rs`. Commit: `refactor(jetty-core): the agent port's messages get their
  own file` (`Refs #283`).
- **Interfaces (Produces):**
  - `AgentOutput::Find { root: String, file_name: String }`.
  - `AgentInput::Found { root: String, file_name: String, paths: Vec<String> }`. `root` and `file_name` are echoed as
    asked. `paths` are full paths built on the normalised root.
  - The port docs say:
    - Find finds the regular files named `file_name` in folders directly inside `root`;
    - a `root` outside the file roots, or a `file_name` that is not one component, gives empty `paths`;
    - the host's caps apply.
  - jetty-agents:
    - `pub(crate) const MAX_FIND_ENTRIES: usize = 16_384` and `pub(crate) const MAX_FOUND: usize = 8`;
    - `pub(crate) fn find_at(open_root: &Path, root: &str, file_name: &str) -> AgentInput` opens the root with
      `open_read_no_follow`, checks that it is a folder, calls `child_folders_holding`, and logs a cut at `debug`;
    - `act` confines `root` through `files::confine`; outside the roots, the answer is `Found` with no paths;
    - the crate doc's host contract gains a Find bullet.
  - Conformance (`adapter_conformance`):
    - `id()` answers the same on three calls; the round trip and its doc sentence go;
    - every `Find` a monitor asks for has an absolute `root` and a one-component `file_name` ("a Find must name one
      file in an absolute folder");
    - garbage adds:
      - `Foreground(Some(_))`: pid 0, `u32::MAX`, a 4 KiB name, 10,000 empty args;
      - each sample's `foreground`;
      - a 1 MiB garbage `FileRead` and `FileAppended`;
      - a 64 KiB garbage `Hook`;
      - `Found` with paths `""`, `"relative"`, `"/no/such/../../etc/passwd"` and 1,000 entries;
    - every `Read`, `Watch` and `Find` the monitor asked for (first outputs included) is answered:
      - a `Read` with 1 MiB of garbage;
      - a `Watch` with a garbage `FileAppended`, then a `FileReset`;
      - a `Find` with `Found` of garbage paths;
      - at most 64 answers in all.
- **Tests:**
  - `conformance/tests.rs`:
    - `an_unsteady_id_fails_conformance` ("same on every call");
    - `activity_at_monitor_start_fails_conformance` (`Flaw::ChattyStart`, "monitor start");
    - `a_find_without_one_file_name_fails_conformance` (`Flaw::BadFind` asks `Find { root: "/state", file_name:
      "a/b" }`);
    - `a_monitor_that_asks_again_is_answered_64_times`: a monitor that asks `Read /state/r` at start and again on
      each `FileRead` of `/state/r` counts those answers in an `AtomicU32`; after `adapter_conformance` the count is
      exactly 64. Show it failing once with the cap at 63.
  - `tests/host/roots.rs`, `a_find_outside_the_roots_finds_nothing`:
    - `Scripted::rooted(&[root]).asking(..)` with Finds on an outside folder, `root/../out`, the sibling
      `root-evil`, `"relative"`, a `file_name` of `"a/b"` and `".."`, and finally a good Find;
    - `EchoMonitor` reports `found <root> <file_name> <paths joined by ,>`;
    - every refused Find answers empty, and the good one names `root/p/f.jsonl` only.
    - Show it failing once with `act` skipping `confine`.
  - The existing conformance tests for both adapters stay green.
- [ ] Step 1. Then write the tests and see them fail. Implement. Run `cargo test -p jetty-core --features conformance
      --lib agent::`, `cargo test -p jetty-agents` and `cargo bench -p jetty-agents --no-run`, with counts. Run the
      untouched check and `scripts/check.sh`. Commit: `feat(jetty-core,jetty-agents): the agent port finds a file in
      a folder's child folders` (`Refs #283 #107`).

## Task 4: The Claude Code monitor finds its transcript with one Find, and splits by job

- **Files:**
  - Modify `crates/jetty-agents/src/claude/monitor.rs` and its tests.
  - Create `src/claude/monitor/{follow,locate,hook,paths}.rs`.
  - Modify `src/files.rs` (folder reads), `benches/replay.rs` (`read`), `src/lib.rs`, the `Read` doc in
    `crates/jetty-core/src/agent/messages.rs` (no folder listing),
    `crates/jetty-platform/src/unix/files.rs` and `lib.rs` (delete `utf8_entry_names` and its test lines), and
    `docs/adr/0019-agent-adapters-and-consent.md`.
- **Requirement:**
  - `start_search` asks `Find { root: projects_str, file_name: "<id>.jsonl" }` and records `finding: Option<String>`.
  - `on_found` acts only when `root` and `file_name` match the pending find:
    - it keeps the paths that pass `inside()`;
    - it watches the encoded folder's match, else the first;
    - with none, it watches the encoded target, or sets `retry_in = RETRY_READS` when the cwd cannot be encoded.
  - Removed: `Search`, `MAX_SCAN_DIRS`, `LISTING_MAX_BYTES`, `scan_projects`, `on_listing`, `next_dir`, `entries` and
    `is_dir_name`. A non-pidfile `FileRead` or `FileMissing` is ignored.
  - `files::read_at` answers a folder with `FileMissing`. `list` and its listing test go, and the bench's folder
    branch goes too.
  - The split, with no behaviour change beyond the above:
    - `monitor.rs`: the struct, `start`, `handle`, session switch, watch and title;
    - `follow.rs`: `Followed` and the pidfile;
    - `locate.rs`: Find;
    - `hook.rs`: `on_hook`, `on_session_start` and `hook_activity`;
    - `paths.rs`: `Paths`, `path_str` and `inside`.

    Each file under ~400 lines.
  - ADR-0019, revised in place:
    - status gains `; revised 2026-12-14 (#283)`;
    - the security bullet (`:39`) becomes "Every monitor read and watch opens … and Find opens its folder the same way
      and each child folder `O_DIRECTORY | O_NOFOLLOW`; folders are never listed for a monitor";
    - the consequence at `:60` reads "a `projects` folder that is itself a symlink is not searched; the encoded
      folder's transcript is still watched through it";
    - a `## Revisions` entry quotes both replaced texts.
- **Tests (`monitor/tests/transcript.rs`; `start`, `file` and `watching_t1` exist; add `find(id)` and `found(..)`
  helpers; `is_io` includes `Find`):**
  - `watching_t1` now expects `find("s-1")` where it expected `read(DIR)`, and `found([T1])` gives `[watch(T1)]`.
  - `transcript_found_by_find` replaces `transcript_found_by_listing_fallback`: `found(["…/b/s-1.jsonl"])` watches it.
  - `the_encoded_folder_wins_when_two_hold_the_session`: `found(["…/a/s-1.jsonl", T1])` gives `[watch(T1)]`.
  - `found_nowhere_watches_the_encoded_target`: `found([])` gives `[watch(T1)]`.
  - `found_nowhere_with_a_long_cwd_finds_again_after_15_pidfile_reads`:
    - state: a 250-character cwd;
    - `found([])` gives `[]`;
    - each of 14 unchanged pidfile reads gives no `Find`, and the 15th gives `[find("s-1")]`.
  - `a_stale_found_is_ignored`:
    - after a switch to `s-2`, `found` for `s-1.jsonl` gives `[]`;
    - a `Found` for another root gives `[]`;
    - the right one then watches.
  - `a_found_path_outside_projects_is_not_watched`: paths `/etc/s-1.jsonl` and `<projects>/../x/s-1.jsonl` count as
    none, so the encoded target is watched.
  - `files.rs`: `a_folder_read_is_missing`.
  - Show `a_stale_found_is_ignored` failing once with the match on `file_name` dropped.
- [ ] The Find switch and the folder read, with tests. Run `cargo test -p jetty-agents`, with counts. Commit:
      `refactor(jetty-agents): the Claude Code monitor finds its transcript with one Find` (`Refs #283 #107`).
- [ ] The split (pure move), then `wc -l crates/jetty-agents/src/claude/monitor.rs crates/jetty-agents/src/claude/monitor/*.rs`.
      Commit: `refactor(jetty-agents): the Claude Code monitor splits into following, locating and hooks`
      (`Refs #283`).
- [ ] The ADR and the platform deletion. Run the untouched check and `scripts/check.sh`. Commit:
      `docs(adr): ADR-0019 searches with Find and lists no folders` (`Refs #283`).

## Task 5: Re-following the same process keeps the pidfile edge (m23)

- **Files:** `src/claude/monitor/follow.rs` and `monitor/tests/follow.rs`.
- **Requirement:** `last_followed: Option<(u32, u64)>` (pid, start ticks), set by `follow` and kept by `unfollow`.
  `follow` resets `pidfile_session` only for a process other than `last_followed`.
- **Tests:**
  - `refollowing_the_same_process_keeps_a_hooks_newer_session`:
    - state: `watching_t1()`, then hook `SessionStart` `s-2` (as `hook_switch_then_unchanged_pidfile_emits_nothing`
      builds it);
    - then `Foreground(None)`, `Foreground(Some(claude(42)))`, and the pidfile still naming `s-1`;
    - no `Session(s-1)` and no `ActivityReset`.
    - Fails today.
  - `a_reused_pid_resets_the_edge`, adversarial: the same pid with `start_ticks` 10 and pidfile `s-1` gives
    `Session(s-1)`.
- [ ] Write, fail, implement, and run `cargo test -p jetty-agents --lib claude::monitor` with counts. Commit:
      `fix(jetty-agents): following the same claude again keeps its pidfile's last session` (`Refs #107`).

## Task 6: A detection change keeps the monitor unless it gains read rights (m24)

- **Files:** `crates/jetty-core/src/agent.rs` (`Detection`, `:157`), `crates/jetty-agents/src/host.rs` (`detect`,
  `start_monitor`), `src/claude/monitor.rs` (`reads_allowed`) and `tests/host/detection.rs`.
- **Interfaces:**
  - `impl Detection { #[must_use] pub const fn is_local(self) -> bool }`: true for `ByProfile`, `ByProcess` and
    `ByHook`.
  - Its doc says that a monitor's rights depend only on `is_local`, so the host keeps a monitor across changes that
    leave read rights the same.
  - `detect` keeps the monitor when the adapter is unchanged and `cur.is_local() || !new.is_local()`, feeding
    `Foreground` if it changed.
  - When the new detection is `ByProcess`, the kept monitor runs the consent offer, factored out of `start_monitor`.
- **Tests:**
  - jetty-core: `only_profile_process_and_hook_are_local`.
  - `tests/host/detection.rs`:
    - `a_hook_detected_agent_found_by_process_keeps_its_monitor`:
      - state as `a_hook_starts_a_monitor_for_a_terminal_without_one`, plus the transcript's bash lines;
      - then `p.exec("claude")` and `Foreground`;
      - the barrier shows no `ActivityReset` and no second `Detected`, and one `ConsentNeeded`.
      - Show it failing once with the old `cur == new` rule.
    - `a_spoofed_app_then_a_real_process_restarts_and_reads` (exists) stays green: gaining rights still restarts and
      resets.
- [ ] Write, fail, implement. Run `cargo test -p jetty-core --lib agent`, then `cargo test -p jetty-agents`, with
      counts. Run the untouched check and `scripts/check.sh`. Commit: `fix(jetty-core,jetty-agents): a detection
      change keeps its monitor unless it gains read rights` (`Refs #107`).

## Task 7: Consent answers and the settings write (m25, m30, m31, m34)

- **Files:**
  - `crates/jetty-agents/src/settings_write.rs` (`read_original`, `:286`; `WriteError`);
  - `src/host/consent.rs` and `src/host.rs` (`on_consent`);
  - `tests/host/{settings,consent}.rs`;
  - `docs/user/agents.md` (the "If Add fails" sentence, `:108-111`) and ADR-0019's consent bullet.
- **Requirement:**
  - `read_original` refuses, after the open and before any backup:
    - `!owned_by_us(&meta)` gives `WriteError::NotOurs(path)`;
    - `mode_bits(&meta) & 0o200 == 0` gives `WriteError::ReadOnly(path)`.

    The copy is in the decisions table.
  - Delete `not_now` and its uses.
  - `remember` returns `Result<(), StoreError>` and keeps its log.
  - `on_consent`'s Never sends the Notice from the decisions table, naming the adapter's display name.
  - The user doc's failure list gains "is read-only or belongs to another user". ADR-0019 gains "Add never writes a
    settings file another user owns or one without its owner's write bit".
- **Tests:**
  - `settings.rs`, `a_read_only_settings_file_is_not_changed`:
    - state: `{}\n`, chmod 0444, `ask_consent(1)`, then `add`;
    - a Notice contains "read-only";
    - the bytes and the mode are unchanged, and `backups(..)` is empty;
    - `claude_in(2)` asks again.
    - Show it failing once with the check removed: the file gets the hooks and stays 0444.
  - `settings.rs`, `a_settings_file_of_another_user_is_not_changed` (skip as root):
    - state: `fx.settings()` is a symlink to `/etc/passwd`;
    - Add gives a Notice containing "belongs to another user", not "cannot parse".
    - Show it failing once without the owner check.
  - `consent.rs`, `a_never_that_cannot_be_saved_gives_a_notice`:
    - state: a store whose `save` returns `StoreError::Newer { .. }`;
    - Never gives a Notice containing "Claude Code" and the store's text;
    - NotNow with the same store gives none (adversarial).
    - Fails today.
  - `not_now_after_a_failed_add_stays_quiet` and `consent_needed_once_and_never_persists` stay green after `not_now`
    goes.
- [ ] Write, fail, implement. Run `cargo test -p jetty-agents`, with counts. Run the untouched check and
      `scripts/check.sh`. Commits:
      `fix(jetty-agents): Add leaves a read-only or another user's settings file alone`,
      `fix(jetty-agents): a Never that cannot be saved says so; Not now is the run's one question`, and
      `docs: the consent dialog's refusals` (all `Refs #107`).

## Task 8: The hook-socket test without a tight bound (m37), and the launch log's agent id (m39)

- **Files:** `crates/jetty-agents/tests/host/hooks.rs` and `crates/jetty-server/src/router/launch.rs` (`:21-32`, plus a
  `#[cfg(test)] mod tests`).
- **Requirement:**
  - m37: `hook_socket_rejects_oversize_and_serves_peers_past_a_silent_one` uses a 10 min line timeout and
    `h.expect` (`WAIT`) for `s-quick`. Then it asserts that the silent peer is still open: a non-blocking read gives
    `WouldBlock`.
  - m39: the debug line adds `agent = %agent.as_str().escape_debug()`.
- **Tests:**
  - m37: show it failing once with a 10 ms line timeout: the silent peer reads as closed.
  - `launch.rs`, `an_invalid_agent_id_is_logged_escaped`:
    - capture logs as `persist.rs`'s `capture_logs` does;
    - `model_launch` on a `LaunchSpec { agent: Some(WireText::cut("Bad\u{1b}[31m")), ..default }` gives
      `launch.agent == None`;
    - the log contains `Bad\u{1b}[31m` (escaped) and no raw ESC byte.
    - Fails today.
- [ ] Run `cargo test -p jetty-agents --test host hooks`, then `cargo test -p jetty-server --lib router::launch`, with
      counts. Run the untouched check and `scripts/check.sh`. Commits:
      `test(jetty-agents): the hook socket test proves concurrency without a tight bound` and
      `fix(jetty-server): the invalid-agent launch log names the id` (both `Refs #107`).

## Task 9: Close the plan

- [ ] **Follow-ups.** Do the closely related ones that need no owner ruling and take half a day or less, landed with
      this work or as a second landing. Candidates:
      - keep the group in `replace_file`'s `FileMode::KeepExisting` (`fchown(temp, None, gid)`, EPERM ignored), the
        rest of m25;
      - what the reviews find in the files above.

      File the rest as issues with a recommendation, and record the numbers in the ledger:
      - #107's Task 11 (one `Resize` per panel toggle, jetty-ui);
      - Review Focus 5, as a comment on #469: Find joins the reader thread.
- [ ] **Rebase:** `git -c rerere.enabled=false rebase main`. Then
      `git log --oneline <old-base>..main -- crates/jetty-agents crates/jetty-core/src/agent* crates/jetty-platform/src/lib.rs crates/jetty-platform/src/unix crates/jetty-server/src/router/launch.rs docs/adr/0019-agent-adapters-and-consent.md docs/user/agents.md`,
      and re-read each change against this plan's code. upgrade-edges may have changed `launch.rs`; context-mount and
      probe-round2 may have changed `jetty-platform` `lib.rs`. Rebuild.
- [ ] **Gate:** `scripts/check.sh` with every count, and the untouched check.
- [ ] **Ledger:** write "## Ledger of rulings" into this file (base sha, Task 0 counts, each ruling). Commit:
      `docs(plans): the agent port plan's ledger of rulings` (`Refs #283`).
- [ ] **Land:** `scripts/land.sh` from the worktree; it prints `land: LANDED <sha> on main`.
- [ ] **Issues**, each with the landed sha:
      - close #283: `gh issue close 283 --comment "Landed in <sha>: …"`;
      - close #107 with a comment listing:
        - what landed: m23, m24, m25, m30, m31, m34, m37, m39 and the conformance items;
        - what was already done, from this plan's "Already done";
        - the issue filed for Task 11.
- [ ] **Retire** this plan per `docs/rules/process/specs-and-plans.md`:
      - walk it section by section: what shipped lives in ADR-0019, the crate docs and `docs/user/agents.md`;
      - `git grep -n 2026-12-14-agent-port` and de-link each hit;
      - delete the file, and commit `docs(plans): retire the agent port plan`, naming the sha of its last version;
      - land it with `scripts/land.sh`.
- [ ] **Clean up:** remove the worktree and the `plan/agent-port` branch. Report: the ledger, the counts, the issues
      filed, and Review Focus 5 as NOT MEASURED.

## Ledger of rulings

Base 9b41d819; rebased onto 30abda51..fd347ee2 `main` before landing (clean; main's changes in this plan's paths were
links-core's `open_regular` `debug_assert` deletion and wire-boundary's consent re-ask in `router/agents`).

Task 0 counts (`scripts/check.sh` at 9b41d819): cargo 129 test results, Passed 6368, Failed 0; script tests Passed 299,
Failed 0; `cargo deny` ok. Per binary: jetty-agents lib 86, `tests/conformance` 3, `tests/host` 66; jetty-core lib 341;
`cargo test -p jetty-core --features conformance --lib agent::` 16. The gate ran green at every task's end (Passed
6373, 6379, 6385, 6387, 6389, 6393, 6394 after Tasks 2-8).

Pre-flight: every cited line was re-located; the "Already done" claims (m12, m14, m20, m36, the duplicate-detection
rule) hold; `AgentInput`/`AgentOutput` are matched only in jetty-core and jetty-agents.

- R1 (Task 6, m24): `Agent.detection` stays the detection the monitor started with (its read rights); a new `latest`
  field drives the consent offer (`new == ByProcess && latest != ByProcess`). The keep rule is the plan's. — Why:
  recording the newest detection as the rights would restart a monitor on ByProcess → ByStatusApp → ByProcess (a
  process exiting to a shell and back). — Cost if wrong: one field.
- R2 (Task 7, m30): with `not_now` deleted, a Not now inserts the adapter into `asked`. — Why: keeps "Not now and Never
  only ever ask less" for a Not now with no pending question (a stale second window). — Cost if wrong: none observable.
- R3: host.rs (756 → 781), files.rs and settings_write.rs were already over ~400 lines and took small edits; their
  splits belong to another plan.
- R4 (Task 1): the settings host tests split once more (`tests/host/settings_guards.rs`) to stay under ~400 lines.
- R5 (Task 2): `ChildFolders::cut` is set only when an entry remains past a cap (the search peeks), not whenever
  `max_found` is reached.
- R6: review Minors waited for the final review's single fix wave instead of entering each task's fix loop.
- R7/R8 (Tasks 3-4): the bench's Find answers as the host does (one level, regular files, cap 8 in directory order, then
  sorted); the host contract's Find bullet says "in its last component".
- R9 (Task 6): a return to ByProcess after ByStatusApp runs the consent offer again: one settings-file read per claude
  start when the integration is present; `asked` prevents a second question. — Cost if wrong: one small read.
- R10-R12 (Task 7): an extra test pins R2; the Never notice names the adapter id if no registered adapter matches
  (unreachable); the host test support gains a failing-store starter.
- R13 (final review, m23): the pidfile edge moved into `on_pidfile`: `pidfile_session` resets only when a confirmed
  pidfile's process differs from the last confirmed one. — Why: the plan's literal "any other process resets it" let a
  shell in front between two runs of the same claude reset the edge. — Cost if wrong: differs only in claude → other
  program → same claude.
- R14 (final review): the fix wave took the review's doc and test minors and the named follow-up "a replaced file keeps
  its group" (`replace_file` `KeepExisting`: `fchown(temp, None, gid)`, EPERM ignored). jetty-config's settings writer
  uses `KeepExisting` too, so its saves now keep the file's group. The EPERM path is NOT MEASURED (needs root).
- R15: the final review's "the conformance suite never drives a real adapter to a Find or a Watch" is a new design:
  filed as #638.
- R16: #634 (a consent question held for an exiting terminal is never asked again) was taken at a peer session's request:
  `AgentCmd::ConsentDropped` in jetty-agents, sent by the router's `router/agents`. This widened the plan's jetty-server
  rule (only `launch.rs`) to `router/agents*` and `tests/agents/consent.rs`; no unlanded plan names those files.
- R17 (#634): a question already sent to a window is reported dropped when that window goes without answering, not when
  its terminal exits (the dialog names no terminal and the integration is global; dropping at exit would ignore that
  window's later Add). A held question is reported at terminal exit, and so is a question that reaches the router after
  its terminal ended. An oversize request the router drops still leaves the host's question pending for the run (a
  re-ask would repeat it); left.

Gate note: `scripts/check.sh` at the #634 fix's head failed once in `release-gate.test.sh` (`t_sigint_stops_and_keeps_partial_results`), the known flake #592; eight reruns on this branch: 1 failure, 7 clean; no script changed here.

Not measured: Review Focus 5 (Find's system calls on a slow filesystem run on the host thread) — commented on #469.
Filed: #637 (#107's Task 11, one `Resize` per activity-panel toggle), #638 (R15).
