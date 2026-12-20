# Agent parity 3 — Codex implementation plan

> **For agentic workers** — Use superpowers:executing-plans or superpowers:subagent-driven-development to implement this plan task by task. Track steps with the checkboxes below.

Bring Codex detection, title, activity and hook setup to parity with Claude Code.
Extend the existing Rust adapter. Resolve a unique thread first, then follow only
its rollout. Keep process, index, rollout and hook parsing separate. Start with
`scripts/new-worktree.sh agent-parity-3` and work in the sibling worktree.

Read [the agent parity design](../specs/2026-12-19-agent-parity-design.md) and
[ADR-0019](../../adr/0019-agent-adapters-and-consent.md) first. Start after the shared
hook settings, JsonLines, FindNested and open file support are on main. Check those
interfaces against their implementations before editing. The discovered profiles
work (#744) owns `BuiltinProfile` and can land independently. Keep its current mark
unless the installed-profile check now passes.

## Global constraints

- Use the workspace Rust toolchain, `serde_json`, existing public agent traits and
  the shared host. Keep vendor formats inside the adapter and its parity case.
- Use synthetic fixtures under `crates/witty-agents/tests/fixtures/parity`. No live
  model calls, network, sign-in, real IDs, prompts or private output in tests.
- No I/O in core, adapter monitors, PTY read loops or rendering. Keep all host
  caps, lexical confinement and symlink checks. A remote status grants no file rights.
- Each step changing a mark edits only that agent's case. Run
  `cargo test -p witty-agents --test parity -- --nocapture` before and after implementation.
  For each target row first reproduce its failure with `Supported`. Restore
  its old mark while implementing. On success expect `now passes`, change
  the row to `Supported` and rerun. Keep any verified upstream limitation
  linked to its open issue.
- Run `scripts/check.sh` before every commit. Report passed and failed counts.
  Stage named paths only. Commit as
  `Ben Page <744035+ben-page@users.noreply.github.com>` with no trailers.
  Rebase onto main, check both branches' changes to shared files and land via
  `scripts/land.sh`. Verify its printed SHA on main. Leave pushing to the owner.

## Review focus

1. A remote invocation or a script argument mentioning Codex cannot grant local access.
2. A rename or duplicate title invalidates the previous watch and pending lookup.
3. Two threads sharing a project never share command activity.
4. A truncated rollout, malformed line or interrupted turn leaves no phantom command.
5. A user hook or untrusted registration never runs twice or silently gains trust.

## Files and test loop

Paths beginning with `src/` or `tests/` are relative to `crates/witty-agents/`.
Preserve the public `CodexAdapter::new(Option<PathBuf>)` and `from_env()` constructors. The case lives
in `tests/parity/cases/codex.rs`. Review `tests/fixtures/codex/README.md` against
the supported CLI. Run `cargo test -p witty-agents codex` for unit tests and the
unfiltered parity binary for rows. Run each named failing test before implementing it.
Finish each task with both runs green, the gate and its own commit.

Use the index and foreground from `codex_only_watches_its_own_local_index`,
the temporary host in `a_read_outside_the_roots_is_missing` and the stream
in `detects_claude_by_process_and_streams_transcript` for the file tests.
For setup, `an_old_global_hook_asks_once_and_add_leaves_one_entry_per_event`
already provides a stale handler and consent round trip.

### Task 1 — Select the local process and restrict file access (#740, #742)

- [ ] Move `src/codex.rs` to `src/codex/mod.rs` alongside the existing
  `src/codex/tests.rs`. Run the original Codex tests unchanged.
- [ ] Set `DetectByProfile`, `DetectByStatus`, `DetectByHook`,
  `DetectHoweverLaunched` and `FileRoots` to Supported for the failing run.
  Add `remote_and_helper_argv_never_grant_reads` covering option values, exec,
  app-server, cloud, remote and a Node script that only mentions codex.js.
  Add `status_only_never_follows_files` and assert no Read, FindNested or Watch.
- [ ] In `src/codex/process.rs`, implement
  `pub(super) fn local_cli(p: &ForegroundProcess) -> bool`. Check the executable
  basename and the actual Node script position. A renamed link must have reliable
  process evidence. Model its resolved executable or identified child in the sample.
  If the fixture supplies only an anonymous binary, keep that row on #740 until
  it can be distinguished. Never infer identity from the working directory.
- [ ] In `AgentAdapter::detect` prefer profile, process, hook, then matching OSC app.
  In `file_roots` return only the absolute index file and sessions directory, or
  nothing without a valid home. Exercise a different foreground CODEX_HOME and
  attempts to read auth.json in `tests/host/roots.rs` with a temporary home.
- [ ] Verify the rows, retaining any evidenced launcher limitation. Commit
  `feat(witty-agents): identify local Codex launches and confine their files`.

### Task 2 — Track the named thread (#741)

- [ ] Make `SessionAndTitle` fail. Add `rename_invalidates_pending_rollout` and
  `ambiguous_name_clears_session` to `src/codex/tests.rs`. Feed two IDs from the
  same cwd, a rename and a stale answer. Expect no watch of the wrong thread.
- [ ] Move the bounded name index into `src/codex/index.rs`. Keep
  `Index::unique(&self, name: &str) -> Option<AgentSessionId>`. Emit Session
  and Title for the unique current match, including a changed name with the same
  ID. On loss or ambiguity clear the saved ID, unwatch stale data and reset activity.
  Retain the existing shortened-title and cold-restore tests. Keep
  `named_thread_resolves_from_the_index` green while adding the title.
- [ ] Verify `SessionAndTitle` and `Resume`. Commit
  `feat(witty-agents): publish the resolved Codex thread title`.

### Task 3 — Follow the rollout (#709)

- [ ] Flip `ActivityFromFiles` and reproduce missing commands. Add
  `only_the_current_thread_can_finish_a_command` and
  `rollout_split_reset_and_oversize` in `src/codex/rollout.rs`. Feed the
  fixture at every byte boundary, a child thread, a second session_meta, a
  malformed record, an oversized line and FileReset. Check order, timestamps,
  command text, output, exit 2 and interruption.
- [ ] Teach `tests/parity/sim.rs` to answer FindNested from the samples with
  exact depth, suffix and newest-first ordering if the shared work has not
  already done so. Test a wrong depth and a suffix collision.
- [ ] Request `FindNested { root: <home>/sessions, depth: 3, suffix: "-<id>.jsonl" }`
  once per newly resolved ID. Match FoundNested against the pending request.
  Ignore stale replies. Require a unique valid rollout filename and matching
  metadata before consuming commands. Unwatch on a switch.
- [ ] Implement `Rollout::feed(&mut self, bytes: &[u8]) -> Vec<ActivityEvent>`
  with shared JsonLines. Use the item ID for paired events, the actual shell
  argument for command text, and the event times and bounded aggregated_output.
  Check status semantics against the supported CLI source. Exit 130 alone does
  not prove a user interruption. Pin the documented cancellation signal in a
  synthetic sample, preserving ordinary failures. Keep #709 open if unresolved.
- [ ] Test host replay with a temporary dated tree in `tests/host/codex.rs`
  registered in `tests/host/main.rs`. Verify the row and commit
  `feat(witty-agents): follow the active Codex rollout`.

### Task 4 — Hook activity and consent (#709, #743)

- [ ] In `src/codex/hooks.rs` test `reduced_tool_pair_keeps_outcome`,
  `unrelated_turn_cannot_interrupt` and `hook_and_rollout_show_one_command`.
  Check the response and Interrupt shapes against the supported version first.
  Never use prompt text as a command. Flip `ActivityFromHooks` and `GlobalHooks`.
- [ ] Implement AgentIntegration using the shared guarded command and JSON merge
  for `$CODEX_HOME/hooks.json`. Reduce tool IDs, turn and session, Bash input,
  bounded result and interruption fields. Pair by ID, discard child activity,
  clear pending commands on reset and reconcile the rollout without duplicates.
- [ ] Pass the hook client argv through the production composition in
  `apps/server/src/lib.rs` and the hook client in `apps/server/src/hook.rs`.
  Both must use the same adapter ID. Preserve disabled-hook benchmarks.
  Extend `tests/host/consent.rs` and `tests/host/settings_guards.rs` for Add, decline,
  backup, read-back, changed file, symlink and existing user commands.
- [ ] Run `cargo test -p witty-server-app -p witty-agents` and parity.
  Commit `feat(witty-agents): integrate Codex hooks with consent`.

### Task 5 — Verify per-launch support and explain limits (#743, #136)

- [ ] Check version-matched hook loading code for command-line layers and trust.
  The recorded configuration parser test alone proves no execution. Test
  `launch_preserves_prompt_and_existing_hooks` using a quoted prompt, an
  existing user override and an installed global entry. Expect unchanged user
  argv and at most one effective Witty handler per event.
- [ ] If supported, implement `launch_plan(&LaunchRequest) -> Option<LaunchPlan>`
  with a process-local override and a case-local decoder to compare parsed entries.
  Verify `LaunchHooks`. Never bypass trust, replace user hooks or silently edit
  global config. If the CLI cannot guarantee this, retain #743 and document the
  upstream constraint. Keep #136's orchestration API out of this change.
- [ ] Confirm `KNOWN_AGENTS` already names Codex. Update the Codex section in
  `docs/user/agents.md` with detection limits, resume, activity, consent and
  Codex review steps. Run the gate and commit
  `feat(witty-agents): handle Codex launches and document hook support`.
- [ ] Check the issue map against the full parity output. Close only completed
  work after landing, leaving #744 for discovered profiles.
