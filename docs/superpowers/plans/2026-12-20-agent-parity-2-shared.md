# Agent parity 2: shared hook and transcript pieces, a nested find, and open files — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give the Codex and Antigravity adapters (plans 3 and 4) what Claude Code's adapter has
privately, plus two new host abilities: finding a session file several dated folders down, and
reading which files an agent process holds open.

**Architecture:** Agent-neutral code moves out of `crates/witty-agents/src/claude/` into
`crates/witty-agents/src/hook_settings.rs` and `jsonl.rs`, with Claude's behaviour unchanged.
`witty-core` gains one request/answer pair (`FindNested`/`FoundNested`), one adapter method
(`open_file_dirs`), one field (`ForegroundProcess::open_files`) and one `ProcessLookup` method;
`witty-agents` and `witty-platform` implement them under ADR-0019's confinement and
`O_NOFOLLOW` rules.

**Tech Stack:** Rust; `serde_json` (already in `witty-agents`); `/proc/<pid>/fd` through
`witty_platform::ProcFs`.

**Spec:** `docs/superpowers/specs/2026-12-19-agent-parity-design.md`, sections "Decided with the
owner" and "Open files as a detection input".

## Global Constraints

- Worktree `~/Solutions/witty-agent-parity-2` from `main` (`scripts/new-worktree.sh agent-parity-2`);
  land with `scripts/land.sh`. Commit as `Ben Page <744035+ben-page@users.noreply.github.com>`; no
  `Co-Authored-By`.
- Can run beside plan 1: it touches `crates/witty-agents/tests/parity/` and `conformance.rs`'s
  `ExpectedService`; this plan touches `witty-core`'s `agent/conformance.rs` (answers for the new
  request) but not `crates/witty-agents/src/conformance.rs`. Rebase onto `main` before landing.
- `witty-core` stays pure: types and the contract only; all I/O in `witty-agents` /
  `witty-platform`.
- No behaviour change for Claude Code: `cargo test -p witty-agents` passes unchanged after Task 1
  and 2 (no test edited except imports).
- Caps, copied into code as named constants: `MAX_FIND_ENTRIES = 16_384` entries read per find (the
  existing constant, shared), `MAX_FOUND = 8` paths, nested depth `1..=4`, `MAX_FDS_READ = 1024`
  descriptors read per process, `MAX_OPEN_FILES = 16` paths kept.
- Nothing here runs on a PTY read loop or the render loop; the find runs on the agent host thread
  inside its time slices (#282), the fd read during foreground sampling.
- ADR-0019 is revised in the same branch (Task 5); `scripts/check.sh` before every commit; name the
  counts.

## Review Focus

1. A Codex `sessions/` tree with years of day folders: the nested find must stop at
   `MAX_FIND_ENTRIES` and still return the newest matches first; test
   `nested_find_stops_at_the_entry_cap_newest_first` (Task 3).
2. A symlinked day folder or a symlinked rollout pointing outside the roots: never followed;
   test `nested_find_follows_no_symlink` (Task 3).
3. A process with thousands of descriptors (a dev server): `open_files` reads at most
   `MAX_FDS_READ` and keeps at most `MAX_OPEN_FILES`; test
   `open_files_stops_at_the_descriptor_cap` (Task 4).
4. A descriptor that points to a deleted file (`… (deleted)`), a socket or a pipe: left out; test
   `open_files_keeps_only_present_regular_files_in_the_dirs` (Task 4).
5. An adapter naming an `open_file_dirs` entry outside its own `file_roots`: the host ignores it
   (confinement), test `open_file_dirs_outside_the_roots_are_ignored` (Task 4).

---

### Task 1: Agent-neutral hook settings

**Files:**
- Create: `crates/witty-agents/src/hook_settings.rs`
- Modify: `crates/witty-agents/src/claude/hooks.rs` (keeps `EVENTS`, `KEPT_FIELDS`, the payload
  reduction and `HookPayload`; calls the shared module)
- Modify: `crates/witty-agents/src/lib.rs` (module; re-export `merge_hooks`/`hooks_present` as today)

**Interfaces:**
- Produces, in `hook_settings`:
  - `pub(crate) const HOOK_MARKER: &str = "witty-server hook";`
  - `pub(crate) type HookEvents = &'static [(&'static str, Option<&'static str>)];`
  - `pub(crate) fn guarded_hook_command(hook_command: &[String]) -> Option<String>` (moved as is,
    with `shell_word`, `double_quoted`)
  - `pub(crate) fn hooks_block(events: HookEvents, command: Option<&str>) -> serde_json::Value`
    (today's `settings_value`, taking the events)
  - `pub(crate) fn merge_hooks_json(current: Option<&[u8]>, addition: &str) -> Result<Vec<u8>, IntegrationError>`
    and `pub(crate) fn hooks_present_json(current: Option<&[u8]>, addition: &str) -> bool`
    (today's `merge_hooks`/`hooks_present` bodies: the JSON `hooks` object shape Claude uses,
    which Codex and `agy`'s portable `hooks.json` share; plan 1's READMEs confirm or refute this,
    and plans 3/4 add a second shape only if refuted).

- [ ] **Step 1: Write the failing test** in `hook_settings.rs`:
  `hooks_block_names_each_event_with_its_matcher` — for
  `&[("SessionStart", None), ("PreToolUse", Some("Bash"))]` and command `"x"`, the value equals
  `{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"x"}]}],"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"x"}]}]}}`
  (copy the exact shape `claude/hooks.rs::settings_value` produces today; adjust the literal to it).
- [ ] **Step 2: Run** `cargo test -p witty-agents hooks_block_names`. Expected: unresolved module.
- [ ] **Step 3: Move** the functions; `claude/hooks.rs` calls `hooks_block(&EVENTS, …)`.
- [ ] **Step 4: Run** `cargo test -p witty-agents`. Expected: every existing test passes untouched,
  plus the new one.
- [ ] **Step 5: Commit** `refactor(witty-agents): share hook settings across adapters`.

### Task 2: Agent-neutral JSON-lines splitting

**Files:**
- Create: `crates/witty-agents/src/jsonl.rs`
- Modify: `crates/witty-agents/src/claude/transcript.rs` (`TranscriptParser` holds a `JsonLines`)

**Interfaces:**
- Produces: `pub(crate) struct JsonLines` with `pub(crate) fn new(max_line: usize) -> Self`,
  `pub(crate) fn feed<'a>(&'a mut self, bytes: &'a [u8], each: impl FnMut(&[u8]))` (calls `each` per
  complete line, skips an oversized line to its newline, keeps the partial tail),
  `pub(crate) fn reset(&mut self)`. `MAX_LINE` (16 MiB) and `KEEP_CAPACITY` (64 KiB) move with it.

- [ ] **Step 1: Write the failing tests** in `jsonl.rs`: `lines_split_across_feeds_join`,
  `an_oversized_line_is_skipped_to_its_newline` (max 8, feed `"123456789\nok\n"` → only `ok`),
  `reset_drops_the_partial_line`.
- [ ] **Step 2: Run** them: unresolved.
- [ ] **Step 3: Implement** by moving the splitting out of `TranscriptParser::feed`.
- [ ] **Step 4: Run** `cargo test -p witty-agents` and `cargo bench -p witty-agents --bench replay -- --test`
  (the replay bench must still build and run once). Expected: all pass.
- [ ] **Step 5: Commit** `refactor(witty-agents): share JSON-lines splitting across adapters`.

### Task 3: `FindNested`: a session file several dated folders down

**Files:**
- Modify: `crates/witty-core/src/agent/messages.rs` (new `AgentOutput::FindNested`, `AgentInput::FoundNested`)
- Modify: `crates/witty-core/src/agent/conformance.rs` (request check and garbage answers, as for `Find` at lines 51, 117, 138)
- Create: `crates/witty-agents/src/files/find_nested.rs`
- Modify: `crates/witty-agents/src/files.rs`, `crates/witty-agents/src/host/terminal.rs:311` (answer it beside `Find`)

**Interfaces:**
- Produces:
  ```rust
  AgentOutput::FindNested { root: String, depth: u8, suffix: String }
  AgentInput::FoundNested { root: String, depth: u8, suffix: String, paths: Vec<String> }
  pub(crate) fn find_nested_at(open_root: &Path, root: &str, depth: u8, suffix: &str) -> AgentInput
  ```
  Semantics (put in the doc comment): regular files exactly `depth` folders below `root` whose
  name ends with `suffix`; at each level child folders are visited in descending name order (dated
  folders: newest first); stops after `MAX_FIND_ENTRIES` entries read in total or `MAX_FOUND`
  paths; paths in the order found. Refused (empty `paths`): `root` outside the adapter's roots or
  not absolute, `depth` outside `1..=4`, `suffix` empty or holding `/` or NUL. Folders opened
  `O_DIRECTORY | O_NOFOLLOW`, files checked with `fstat` as in `find.rs`.

- [ ] **Step 1: Write the failing tests** in `find_nested.rs` on a `tempfile` tree
  `sessions/2025/01/02/rollout-a-X.jsonl`, `sessions/2026/12/19/rollout-b-X.jsonl`,
  `sessions/2026/12/19/rollout-c-Y.jsonl`:
  `nested_find_returns_matches_newest_folder_first` (suffix `-X.jsonl`, depth 3 → `[…2026/12/19/rollout-b-X.jsonl, …2025/01/02/rollout-a-X.jsonl]`),
  `nested_find_refuses_bad_requests` (depth 0, depth 5, suffix `a/b`, empty suffix, relative root → empty),
  `nested_find_follows_no_symlink` (a symlinked day folder and a symlinked file are not found),
  `nested_find_stops_at_the_entry_cap_newest_first` (a tree over the cap; the newest match is still found, the oldest is not).
  In `witty-core`: `conformance_rejects_a_relative_nested_root` and garbage `FoundNested` answers in `run_monitor`.
- [ ] **Step 2: Run** `cargo test -p witty-core -p witty-agents nested`. Expected: compile errors.
- [ ] **Step 3: Implement** the variants, `find_nested_at`, the host dispatch (confined like `Find`).
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: all pass. A `match` on `AgentOutput`
  elsewhere that no longer compiles gets the new arm (the router ignores it; it is host-only).
- [ ] **Step 5: Commit** `feat(witty-agents): find a session file several dated folders down`.

### Task 4: Open files as a detection input

**Files:**
- Modify: `crates/witty-core/src/agent.rs` (`ForegroundProcess::open_files`, `AgentAdapter::open_file_dirs`)
- Modify: `crates/witty-core/src/ports.rs:295` (`ProcessLookup`: `fn open_files(&self, pid: u32, dirs: &[String]) -> Vec<String>`, default `Vec::new()`)
- Modify: `crates/witty-platform/src/unix/procfs.rs` (`ProcFs::open_files`)
- Modify: `crates/witty-agents/src/processes.rs` (`SystemProcesses::open_files`)
- Modify: `crates/witty-agents/src/host/foreground.rs:40` (`sample` fills `open_files`)

**Interfaces:**
- Produces:
  - `ForegroundProcess { …, pub open_files: Vec<String> }` — open regular files, absolute, each
    directly inside one of the adapters' `open_file_dirs`; at most `MAX_OPEN_FILES`.
  - `fn open_file_dirs(&self) -> Vec<String> { Vec::new() }` on `AgentAdapter`: absolute folders;
    the host keeps only those inside the adapter's own `file_roots`.
  - `pub fn open_files(&self, pid: u32, dirs: &[PathBuf]) -> Vec<String>` on `ProcFs`: `readlink`
    of `/proc/<pid>/fd/<n>` for at most `MAX_FDS_READ` entries; keeps a target whose parent equals
    one of `dirs`, that does not end in `" (deleted)"`, and that `fstatat`-checks as a regular file
    (no following of a symlink in the last component); at most `MAX_OPEN_FILES`.

- [ ] **Step 1: Write the failing tests**:
  in `procfs.rs` against a fake `/proc` root (`ProcFs::at`, as existing tests do, with `fd/`
  symlinks into a temp folder): `open_files_keeps_only_present_regular_files_in_the_dirs`
  (a file in the dir kept; a file in a sub-folder, a `socket:[1]` target, a `(deleted)` target, a
  file in another dir left out), `open_files_stops_at_the_descriptor_cap` (2000 fds → at most
  `MAX_FDS_READ` read, at most `MAX_OPEN_FILES` kept);
  in `host/tests.rs`: `open_file_dirs_outside_the_roots_are_ignored` and
  `sampled_process_carries_the_open_files_an_adapter_names` (a scripted adapter with
  `open_file_dirs = [<root>/presence]`; the `DetectContext.foreground` it sees holds
  `<root>/presence/<uuid>.lock`).
- [ ] **Step 2: Run** `cargo test -p witty-platform -p witty-agents open_file`. Expected: compile errors.
- [ ] **Step 3: Implement.** The host gathers the dirs once at start (like `roots`), passes them
  to `ProcessLookup::open_files` from `sample`. Other platforms keep the default empty list (no
  `#[cfg]` in core logic).
- [ ] **Step 4: Run** `cargo test --workspace`. Expected: all pass.
- [ ] **Step 5: Commit** `feat(witty-agents): sample the files an agent holds open`.

### Task 5: Revise ADR-0019 and land

**Files:**
- Modify: `docs/adr/0019-agent-adapters-and-consent.md` (the security rules list and the Codex bullet)

- [ ] **Step 1:** Replace "It supplies no command text." in the Codex bullet with the rule plan 3
  will follow: once the thread id is known (title match or hook), the monitor may find that
  thread's rollout with `FindNested` under `$CODEX_HOME/sessions` and follow it; it still never
  matches a thread by working folder. Add a bullet: `FindNested`'s caps and refusal rules; and one
  for open files: sampled only in folders an adapter names inside its roots, regular files only,
  capped, never followed through a symlink. Date the revision 2026-12-20.
- [ ] **Step 2:** `scripts/check.sh`; quote the counts. Commit
  `docs(adr): let adapters find nested session files and see open files`.
- [ ] **Step 3:** `scripts/land.sh`; quote `land: LANDED <sha> on main`. Remove the worktree and
  branch.
