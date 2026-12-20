# Agent parity 1: the parity suite and its gap tickets — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A parity table in `cargo test` that checks every Claude Code capability against Claude
Code, Codex and Antigravity (`agy`), passing for Claude and marking every Codex and `agy` gap with
its own open issue.

**Architecture:** A new test binary `crates/witty-agents/tests/parity/` drives each adapter only
through the public traits (`AgentAdapter`, `AgentIntegration`, `AgentMonitor`), with a simulated
host answering `Read`/`Watch`/`Find` from hand-written sample files. Each row returns
`Result<(), String>`; a case's mark per row is `Supported` (must pass) or `KnownGap(issue)` (must
fail), so a mark can never go stale.

**Tech Stack:** Rust (workspace toolchain), `witty-core` with feature `conformance`, `serde_json`,
`tempfile`; `gh` for issues.

**Spec:** `docs/superpowers/specs/2026-12-19-agent-parity-design.md` (read it first: the row list,
the decisions with the owner, and the recon of each CLI's formats are there).

## Global Constraints

- Every change in worktree `~/Solutions/witty-agent-parity`, branch `plan/agent-parity`; land with
  `scripts/land.sh` (core rules). Commit as `Ben Page <744035+ben-page@users.noreply.github.com>`.
  No `Co-Authored-By` trailers.
- No live CLI runs in any test; no network; no sign-in.
- Samples are hand-written in each CLI's format, never copied from the owner's files: no path
  under `/home/`, no real prompt or command output, no ids seen on the owner's machine. Use
  `/work/project` for folders and made-up UUIDs.
- Two marks only: `Supported` and `KnownGap(u32)`. A row is never deleted or skipped to make an
  adapter pass.
- No vendor `match` outside an adapter's case file; rows are written once, for every case.
- Issue text is public: preview every title and body with the owner before `gh issue create`.
- `scripts/check.sh` passes before every commit; name the counts ("Passed: N, Failed: 0").

## Review Focus

1. A `KnownGap` row that fails for the wrong reason (a panic in the harness, a missing sample)
   still "fails as expected" and hides a broken check: each row's error must name what was
   missing, and Task 3's harness test checks a row that panics is reported as a panic, not a gap.
2. A sample that is accidentally a real file from the owner's machine: Task 4's scrub test greps
   every fixture for `/home/`, the owner's username and UUIDs from `~/.codex/session_index.jsonl`.
3. A row that passes for Claude only because of Claude-shaped expectations (a `--settings` flag, a
   `projects/` path): rows assert outcomes from the case's own expectations, never literals.
4. An adapter that panics inside a row: caught with `catch_unwind` and reported as `Err("panicked:
   …")`, which a `Supported` mark rejects and a `KnownGap` mark accepts only with that text shown
   in the test output.
5. A new agent added to `KNOWN_AGENTS` with no parity case: Task 7's test fails until it has one.

---

### Task 1: Measure the formats still unknown

No code. Output: one `README.md` per adapter in `crates/witty-agents/tests/fixtures/<adapter>/`
(`claude/` exists; add `codex/` and `agy/`), each listing the CLI version, every file and hook
format the samples follow, and how each fact was measured (a command, a doc URL, or "owner ran …").

- [ ] **Step 1: Codex hooks.** Find where Codex 0.179 reads hook definitions (a `hooks.json` in
  `$CODEX_HOME`, a `[hooks]` table in `config.toml`, or both) and whether a launch can pass hooks
  for one process only (`codex -c key=value`). Sources: Context7 or the Codex docs, `codex
  features list`, `strings` on the native binary
  (`/usr/lib/node_modules/@openai/codex/node_modules/@openai/codex-linux-x64/vendor/*/bin/codex`).
  Record each hook event's JSON payload fields (`session_id`, `transcript_path`, `cwd`,
  `tool_name`, `tool_input`, `tool_response`…) as the docs or schema strings give them.
- [ ] **Step 2: Codex rollout and index formats.** From the owner's local files, read only the
  shapes (keys and types, never values): `session_meta`, `event_msg`/`item_completed` with `item.type
  == "CommandExecution"` (fields `command`, `cwd`, `status`, `exit_code`, `duration`,
  `aggregated_output`), a subagent's command if present, and `session_index.jsonl`. Also note
  whether the `status` of an interrupted command differs from `failed`.
- [ ] **Step 3: `agy` OSC 7501 app and title.** Ask the owner to run
  `script -q -c agy /tmp/agy-osc.log`, ask one question, and quit; then
  `grep -ao $'\e]7501;[^\a\e]*' /tmp/agy-osc.log | sort -u`. Record the `app` value and whether a
  title field appears. Delete the log after.
- [ ] **Step 4: `agy` hook payloads.** Ask the owner to run one short session with a logging hook
  passed for that session only:
  `agy --settings '<json>'` where the JSON registers `SessionStart`, `PreToolUse`, `PostToolUse`
  and `Stop` hooks running `sh -c 'cat >> /tmp/agy-hooks.jsonl; echo >> /tmp/agy-hooks.jsonl'`
  (find the exact `settings.json` hook shape in `agy`'s docs or `/hooks` first). Have `agy` run
  `pwd` and `ls /witty-example-nonexistent`. Record each event's keys and the field carrying the
  conversation id. If `--settings` cannot carry hooks, record that, and capture through a plugin
  `hooks.json` the owner adds and removes. Delete the log after.
- [ ] **Step 5: Commit** the three READMEs:
  `git add crates/witty-agents/tests/fixtures/{codex,agy}/README.md crates/witty-agents/tests/fixtures/claude/README.md`
  then `git commit -m "docs(witty-agents): record Codex and Antigravity formats for parity samples"`.

### Task 2: Let the service conformance take any adapter

**Files:**
- Modify: `crates/witty-agents/src/conformance.rs` (`ExpectedService`, `request`, `agent_service_conformance`)
- Modify: callers in `crates/witty-agents/src/host/tests.rs:654-680`,
  `crates/witty-server/tests/agents/support.rs:170-190`,
  `crates/witty-server/src/router/agents/tests.rs:581-590`,
  `crates/witty-server/src/router/folders/tests.rs:403`

**Interfaces:**
- Produces: `ExpectedService { adapter: AdapterId, argv: Vec<String>, plan, resume, hooks }`
  with `Default` keeping today's values (`claude-code`, `["claude", "--verbose"]`);
  `pub fn request_for(expected: &ExpectedService) -> LaunchRequest`. `request()` stays as
  `request_for(&ExpectedService::default())`.

- [ ] **Step 1: Write the failing test** in `crates/witty-agents/src/host/tests.rs`:
  `service_conformance_runs_for_codex` builds a host with `CodexAdapter::new(Some(dir))` only and
  calls `agent_service_conformance` with
  `ExpectedService { adapter: AdapterId::new("codex")?, argv: vec!["codex".into()], ..Default::default() }`;
  asserts the returned commands' `StatusApp.app == "codex"`.
- [ ] **Step 2: Run** `cargo test -p witty-agents service_conformance_runs_for_codex`. Expected:
  compile error (no field `adapter`).
- [ ] **Step 3: Implement**: replace `CLAUDE_CODE_ID` and the literal argv in
  `agent_service_conformance` with `expected.adapter` and `expected.argv`.
- [ ] **Step 4: Run** `cargo test -p witty-agents -p witty-server`. Expected: all pass, the new
  test included.
- [ ] **Step 5: Commit** `test(witty-agents): run the service conformance for any adapter`.

### Task 3: The parity harness

**Files:**
- Create: `crates/witty-agents/tests/parity/main.rs` (module list, one `#[test]` per row)
- Create: `crates/witty-agents/tests/parity/case.rs` (`Row`, `Mark`, `ParityCase`, `Expect`)
- Create: `crates/witty-agents/tests/parity/sim.rs` (the simulated host)
- Create: `crates/witty-agents/tests/parity/rows.rs` (one fn per row)
- Modify: `crates/witty-agents/Cargo.toml` (`[[test]] name = "parity" path = "tests/parity/main.rs"` if the layout needs it)

**Interfaces:**
- Produces:
  ```rust
  pub enum Row { DetectByProfile, DetectByProcess, DetectHoweverLaunched, DetectByHook,
      DetectByStatus, SessionAndTitle, ActivityFromFiles, ActivityFromHooks, LaunchHooks,
      GlobalHooks, Resume, FileRoots, BehindShell, BuiltinProfile, UserDocs }
  pub enum Mark { Supported, KnownGap(u32) }
  pub struct ParityCase {
      pub name: &'static str,
      pub adapter: Arc<dyn AgentAdapter>,
      pub expect: Expect,
      pub mark: fn(Row) -> Mark,
  }
  pub struct Expect {
      pub id: &'static str,              // adapter id and OSC 7501 app
      pub display_name: &'static str,    // the docs heading
      pub processes: Vec<ForegroundProcess>,          // each must detect ByProcess
      pub launched: Vec<ForegroundProcess>,           // npx/wrapper/renamed: must detect
      pub not_agents: Vec<ForegroundProcess>,         // e.g. `codex exec`: must not
      pub files: Vec<(String, Vec<u8>)>,              // the sample session files, absolute paths
      pub hooks: Vec<Vec<u8>>,                        // hook payloads in order
      pub session: &'static str,
      pub title: Option<&'static str>,
      pub activity: Vec<(String, CommandOutcome)>,    // commands in order, subagent's left out
      pub resume: Vec<String>,                        // argv for `session`
      pub settings_path: Option<String>,              // the global hooks file
      pub activity_source: ActivitySource,            // Files (Claude, Codex) or HooksOnly (agy)
      pub secrets: Vec<String>,                       // paths no file root may cover, e.g. `<home>/auth.json`
  }
  pub enum ActivitySource { Files, HooksOnly }
  pub fn cases() -> Vec<ParityCase>   // in main.rs, one per agent
  pub type RowFn = fn(&ParityCase) -> Result<(), String>;
  ```
  `sim::drive(adapter, cx: MonitorContext, inputs: Vec<AgentInput>, files: &[(String, Vec<u8>)]) -> Vec<AgentOutput>`:
  starts a monitor, feeds inputs, answers each `Read`/`Watch`/`Find` from `files` (a `Watch`
  gets the file's bytes as one `FileAppended`), loops until no request is left or 256 rounds, and
  returns every output. Panics inside the adapter are caught (`catch_unwind`) and returned as
  `Err("panicked: <msg>")` by the row.

- [ ] **Step 1: Write the harness's own tests** in `main.rs` against a test-only stand-in adapter
  (a `GenericAdapter`-based case with every mark `KnownGap(0)` except `DetectByStatus`):
  `supported_row_failing_is_reported` (a `Supported` row returning `Err` fails with the row and
  case named), `known_gap_row_passing_is_reported` (message contains
  `"now passes: remove KnownGap(#0)"`), `panicking_row_is_named` (`Err` starts with `"panicked:"`).
- [ ] **Step 2: Run** `cargo test -p witty-agents --test parity`. Expected: compile errors.
- [ ] **Step 3: Implement** `case.rs`, `sim.rs`, and `fn check(row: Row, f: RowFn)` in
  `main.rs` that runs `f` for every case and collects every mismatch before failing, one line
  each: `"<case>: <row>: supported but failed: <err>"` or
  `"<case>: <row>: now passes: remove KnownGap(#<n>)"`.
- [ ] **Step 4: Implement the rows** in `rows.rs`. Each row asserts only from `case.expect`:
  - `DetectByProfile`: `profile_adapter = Some(id)` → `Detection::ByProfile`.
  - `DetectByProcess`: each of `processes` → `ByProcess`; each of `not_agents` → not `ByProcess`.
  - `DetectHoweverLaunched`: each of `launched` → `ByProcess` (identity files from `files`
    supplied through `identity_files` as the host would).
  - `DetectByHook` / `DetectByStatus`: `hook_seen` / `status_app = Some(id)` alone → `ByHook` /
    `ByStatusApp`; and the order profile > process > hook > status holds (rows build the mixed
    contexts).
  - `SessionAndTitle`: `sim::drive` with a local process detection and `files` →
    outputs contain `Session(session)` and, if `title` is set, `Title(title)`.
  - `ActivityFromFiles`: same drive, no hooks → `Activity` events, reduced to
    `(command, outcome)` in finish order, equal `activity`.
  - `ActivityFromHooks`: drive with `hooks` as `AgentInput::Hook` (each passed through
    `integration().reduce_hook` first, as the host does) and no files → same list.
  - `LaunchHooks`: `launch_plan(&request)` is `Some` and its hook entries equal the global
    integration's (compare the parsed hook commands, not bytes).
  - `GlobalHooks`: `integration()?.global_integration()` names `settings_path`;
    `apply_integration(None)` then `integration_present(Some(&out))` is true; applying twice is a
    no-op; existing user entries in a sample settings file survive.
  - `Resume`: `resume_command(session) == Some(resume)`; an unsafe id (`"-rf"`, `"a/b"`) gives `None`.
  - `ActivityFromFiles` with `ActivitySource::HooksOnly`: passes when the case has no transcript
    `files`, `ActivityFromHooks` passes, and the `UserDocs` section says hooks are needed (the
    spec's rule for `agy`).
  - `FileRoots`: every path in `files` is inside a `file_roots()` entry, and no root equals or
    contains any path in `secrets`.
  - `BehindShell`: read `crates/witty-agents/src/host/background.rs` first; drive the host's
    background check with the agent process behind a shell, through the host test support in
    `tests/host/support.rs`, and require it reported. If that needs the real host, build one per
    case with only that adapter (Task 2 shows how).
  - `BuiltinProfile`: `witty_config::default_profiles()` has a profile with `agent == Some(id)`
    and `witty_config::KNOWN_AGENTS` contains `id` (dev-dependency on `witty-config`).
  - `UserDocs`: `docs/user/agents.md` (from `CARGO_MANIFEST_DIR/../../docs`) has the heading
    `## <display_name>`.
- [ ] **Step 5: Run** `cargo test -p witty-agents --test parity`. Expected: the three harness
  tests pass (no agent cases yet).
- [ ] **Step 6: Commit** `test(witty-agents): add the agent parity harness`.

### Task 4: The Claude Code case, every row Supported

**Files:**
- Create: `crates/witty-agents/tests/parity/cases/claude.rs`
- Create: `crates/witty-agents/tests/fixtures/parity/claude/` (transcript, pidfile, hook payloads, settings sample)
- Create: `crates/witty-agents/tests/parity/scrub.rs`

**Interfaces:**
- Consumes: Task 3's `ParityCase`, `Expect`.
- Produces: `pub fn claude() -> ParityCase`.

The scenario, the same for every agent: a session starts in `/work/project`; the agent runs `pwd`
(passes) and `ls /witty-example-nonexistent` (fails); a `sleep 600` is interrupted; the session is
renamed `parity sample`; a subagent runs `echo sub` (left out of the activity); the transcript
restarts once (an `ActivityReset`, then the list continues).

- [ ] **Step 1: Write the scrub test** `fixtures_hold_no_private_data`: every file under
  `tests/fixtures/parity/` contains no `/home/`, no `$USER`'s value, and none of the ids in
  `$CODEX_HOME/session_index.jsonl` or `~/.claude/projects/*/` file stems when those exist
  (skip each source silently when absent, so CI without them still runs the path check).
- [ ] **Step 2: Write the samples** and `claude()` with `mark: |_| Mark::Supported`.
- [ ] **Step 3: Run** `cargo test -p witty-agents --test parity`. Expected: every row passes for
  Claude. A failure here is a harness or sample bug, not a Claude gap: fix it, do not mark it.
- [ ] **Step 4: Prove each row can fail**: for each row, break the Claude sample it reads (one at a
  time, locally, not committed) and watch that row fail; record the 15 results in the commit
  message body.
- [ ] **Step 5: Commit** `test(witty-agents): hold Claude Code to every parity row`.

### Task 5: The Codex case

**Files:**
- Create: `crates/witty-agents/tests/parity/cases/codex.rs`
- Create: `crates/witty-agents/tests/fixtures/parity/codex/` (`sessions/2026/12/19/rollout-2026-12-19T10-00-00-<uuid>.jsonl`, `session_index.jsonl`, one payload per hook event, a settings sample in the format Task 1 found)

**Interfaces:**
- Produces: `pub fn codex() -> ParityCase` using `CodexAdapter::new(Some("/work/codex-home".into()))`.

- [ ] **Step 1: Write the samples** following `fixtures/codex/README.md`. `processes` holds
  `codex` by name and the native binary by `exe`; `launched` holds `node …/@openai/codex/bin/codex.js`
  and a renamed link; `not_agents` holds `codex exec`, `codex app-server`, `codex --remote`.
- [ ] **Step 2: Mark every row `Supported`** and run the suite. Record which rows fail and why
  (one line each) in a scratch list: these are the gaps.
- [ ] **Step 3: Check each failure is a real gap**, not a sample mistake: for each, show the
  adapter code that lacks the capability (`crates/witty-agents/src/codex.rs:<line>`).
- [ ] **Step 4: Mark the failing rows `KnownGap(0)` temporarily** and run: all green. Commit
  `test(witty-agents): hold Codex to the parity rows`. Task 8 replaces each `0` with its issue.

### Task 6: The Antigravity case

**Files:**
- Create: `crates/witty-agents/tests/parity/cases/agy.rs`
- Create: `crates/witty-agents/tests/fixtures/parity/agy/` (hook payloads per event; a presence
  lock listing for `open_files` is not possible until plan 2, so leave it out; no transcript: the
  spec rules SQLite out)

**Interfaces:**
- Produces: `pub fn agy() -> ParityCase` using `GenericAdapter::new()` as the stand-in until plan 4.
  `Expect.id` is the `app` Task 1 measured; `display_name` is `"Antigravity"`;
  `files` is empty and `activity_source` is `HooksOnly` (Claude and Codex are `Files`);
  `secrets` holds `/work/gemini/antigravity-cli/settings.json`'s sibling credential files as
  Task 1 lists them.

- [ ] **Step 1: Write the samples and the case**, every row `Supported`.
- [ ] **Step 2: Run**; the failing rows are the `agy` gaps (expect nearly all but
  `DetectByStatus`).
- [ ] **Step 3: Mark them `KnownGap(0)`**, run green, commit
  `test(witty-agents): hold Antigravity to the parity rows`.

### Task 7: Every known agent has a case

**Files:**
- Modify: `crates/witty-agents/tests/parity/main.rs`

- [ ] **Step 1: Write the failing test** `every_known_agent_has_a_case`: every id in
  `witty_config::KNOWN_AGENTS` and every adapter id from a list that mirrors
  `apps/server/src/lib.rs::registered_adapters` (except `generic`) has a case in `cases()`.
  Show it failing once by temporarily removing the Codex case.
- [ ] **Step 2: Run** green with all cases; commit `test(witty-agents): require a parity case per agent`.

### Task 8: File the gap issues

- [ ] **Step 1: Draft one issue per (agent, row) gap**: title a plain sentence ("Codex commands
  do not appear in the activity panel without hooks"), body: what the user sees, what Claude does,
  the parity row name and file `crates/witty-agents/tests/parity/rows.rs`, the spec path, the plan
  that will close it (3 for Codex, 4 for `agy`). Group rows that one change closes into one issue.
  Link existing issues instead of duplicating: #709 is Codex `ActivityFromFiles`/`ActivityFromHooks`;
  #136 names the Codex launch prompt.
- [ ] **Step 2: Preview every title and body with the owner** in one message; wait for approval.
- [ ] **Step 3: Create them** with `gh issue create --label feature`, record each number, and
  replace each `KnownGap(0)` with its issue. Comment on #105 with the list.
- [ ] **Step 4: Run** `scripts/check.sh`; commit `test(witty-agents): link each parity gap to its issue`.

### Task 9: Land, then write plans 3 and 4

- [ ] **Step 1:** `scripts/land.sh` from the worktree; quote the `land: LANDED <sha> on main` line.
- [ ] **Step 2:** With the measured formats in hand, write
  `docs/superpowers/plans/YYYY-MM-DD-agent-parity-3-codex.md` and `…-4-agy.md` (superpowers
  writing-plans), each task flipping named `KnownGap` rows to `Supported`. Fold the built-in
  profiles and docs (spec plan 5) into them. Note that adding built-in profiles moves the
  Ctrl+Shift+N place shortcuts (`profile_bindings`): the profiles go after `Claude Code here`.
  Land the two plans (docs only).
