# Agent parity 4 — Antigravity implementation plan

> **For agentic workers** — Use superpowers:executing-plans or superpowers:subagent-driven-development to implement this plan task by task. Track steps with the checkboxes below.

Give local Antigravity CLI conversations detection, title, resume, command activity
and the closing guard. Build a Rust adapter for `agy` using the process's presence
lock and native JSON hooks. Keep the generic OSC fallback last. Start with
`scripts/new-worktree.sh agent-parity-4` and work in the sibling worktree.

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

1. A reused PID, deleted lock or unrelated wrapper cannot acquire a session.
2. Multiple locks or disagreeing IDs cannot resume the wrong conversation.
3. Child tool calls, background completions and duplicate hooks cannot corrupt the panel.
4. A stale, invalid or symlinked hook file stays intact when a user declines or edits it.
5. A machine without open-file sampling still gets hook activity and remote status.

## Files and test loop

Paths beginning with `src/` or `tests/` are relative to `crates/witty-agents/`.
The parity case is `tests/parity/cases/agy.rs`. Read `tests/fixtures/agy/README.md`
and the [native hook schema](https://antigravity.google/docs/hooks/).
Run `cargo test -p witty-agents antigravity` for unit tests and the full parity
binary for row changes. Run each named test red first, then green. Run the gate
and commit each task separately.

Use the scripted shell from `an_agent_started_behind_the_prompt_is_found`,
the host in `a_hook_starts_a_monitor_for_a_terminal_without_one` and the changed
settings in `a_file_changed_since_it_was_read_is_not_overwritten`. The restore
test `codex_restore_uses_the_saved_thread_instead_of_starting_over` provides
a saved terminal and checks its restored command.

### Task 1 — Register and detect the local CLI (#745)

- [ ] Confirm the OSC 7501 app and title fields for the supported version from
  upstream or an owner-supplied, sanitized observation. The generic case uses
  `agy` provisionally. If the app is a valid AdapterId, use it consistently.
  If the app cannot be an ID, keep a safe ID and expose a defaulted status
  app method on AgentAdapter as the design specifies. Feed the actual app
  separately from the ID in the case, status detection and observed_title.
  Never claim arbitrary OSC applications in the dedicated adapter.
- [ ] Create `src/antigravity/mod.rs` and `src/antigravity/tests.rs`.
  In the case replace GenericAdapter with
  `AntigravityAdapter::new(Some("/work/gemini".into()), hook_command)`.
  Set `DetectByProfile`, `DetectByProcess`, `DetectByHook`, `DetectHoweverLaunched`
  and `BehindShell` to Supported for the failing run. Keep `DetectByStatus`.
  Add `print_server_and_unrelated_wrappers_are_excluded`,
  `deleted_and_reused_locks_are_ignored` and `remote_status_requests_nothing`.
  Give the launcher samples a real process signal by adding the sample lock
  to open_files. Test the same argv without a lock.
- [ ] Implement `pub fn new(home: Option<PathBuf>, hook_command: Vec<String>) -> Self`
  on AntigravityAdapter. The home argument is the Gemini base folder. Limit
  file_roots and open_file_dirs to `antigravity-cli/presence` below that base.
  Match a local executable, or a verified process holding a direct child UUID
  lock. Apply profile, process, hook, status precedence. Preserve `FileRoots`.
- [ ] Export the adapter in `src/lib.rs`. Register it before generic in
  `apps/server/src/lib.rs` for both service and hook client. Check
  `apps/server/src/hook.rs` and the disabled-hook benchmark composition.
  Add its ID and Antigravity to `crates/witty-config/src/schema/profiles.rs`
  in the same commit. Update registry expectations in `apps/server/src/hook/tests.rs`.
  Implement launch_command if discovered profiles have landed. Keep profile
  discovery out of the adapter.
- [ ] Run `cargo test -p witty-server-app -p witty-agents -p witty-config`
  including registry, adapter and monitor conformance. Verify detection and the
  shell guard. Commit `feat(witty-agents): detect Antigravity CLI conversations`.

### Task 2 — Associate the title and resume safely (#746)

- [ ] Flip `SessionAndTitle` and `Resume`. In `src/antigravity/monitor.rs` test
  `conflicting_ids_clear_resume`, `second_lock_is_ambiguous`,
  `hook_identifies_session_without_open_files` and `brief_status_preserves_session_id`.
  Use the case UUID, then a different UUID on the same process. Ensure a new
  foreground cannot inherit the old identity.
- [ ] Implement `fn conversation(process: &ForegroundProcess, dir: &Path) -> Option<AgentSessionId>`
  for exactly one matching lock. Emit Session or SessionCleared and reset activity
  on conversation change. Accept a validated root SessionStart when sampling is
  unavailable. Clear the ID when observations disagree.
- [ ] Expose `AgentAdapter::integration` and implement `AgentIntegration::reduce_hook`
  in `src/antigravity/hooks.rs`. The session row replays the entire hook stream.
  Reduce SessionStart, both tool events and Stop to the event and bounded IDs.
  Keep child IDs distinct so the monitor ignores them. Until setup is available,
  return None for global_integration, false for integration_present and
  IntegrationError::Unsupported for apply_integration.
- [ ] Exercise `Expect::status_report` through `rows::observed_title` and run
  `cargo test -p witty-server agent_session_name_beats_program_title_but_not_custom`
  for the title precedence in `crates/witty-server/src/view.rs`. Test a rename,
  a brief report without a title, and a remote title. Verify that a missing
  title preserves session identity. Never derive the ID from title text.
- [ ] Implement `resume_command(&AgentSessionId) -> Option<Vec<String>>` for
  `["agy", "--conversation", "<uuid>"]`. Reject flags, paths and non-UUIDs.
  Test restore beside the Codex test in `apps/server/src/lib.rs`.
  Verify both rows and commit `feat(witty-agents): restore Antigravity conversations`.

### Task 3 — Receive tool activity and document the hook requirement (#747, #749)

- [ ] In `src/antigravity/hooks.rs` add `foreign_child_is_ignored`,
  `duplicate_finish_is_idempotent`, `late_finish_cannot_cross_sessions` and
  `malformed_result_cannot_report_success`. Verify cancellation and run_command
  response wording against the supported version before setting the fixtures.
  Make `ActivityFromHooks`, `ActivityFromFiles` and `UserDocs` fail.
- [ ] Extend `AgentIntegration::reduce_hook` and the monitor's Hook handling.
  Keep bounded conversation IDs, event, toolCall.id, toolCall.name,
  args.CommandLine, result and error. Drop prompts and unrelated tools. Pair
  starts and finishes by conversation and tool ID. Exclude child conversations.
  Check exit 0, exit 2, interrupted sleep and a missing post event.
- [ ] Add `## Antigravity` to `docs/user/agents.md`. State that command activity
  requires hooks, describe resume and the no-sampling fallback, and explain
  how the tab gets its title. Keep the hooks-only file row and no transcript
  samples. Do not read the SQLite store or decode protobuf.
- [ ] Verify all three rows and commit
  `feat(witty-agents): show Antigravity tool activity from hooks`.

### Task 4 — Offer setup with consent (#748)

- [ ] Set `GlobalHooks` to Supported. Add `native_groups_keep_user_handlers`
  and `unchanged_consent_is_required` in `tests/host/settings_guards.rs`
  using the host fixture and a temporary Gemini base. Include an unrelated
  named group, a disabled group, a stale Witty command and malformed JSON.
- [ ] In `src/antigravity/settings.rs` implement global_integration,
  integration_present and apply_integration. Use `config/hooks.json` and
  the native named-group shape. Reuse the guarded command. Keep user-owned
  names and order. Show the exact addition, back up, check unchanged, keep
  symlinks and verify the result through the existing host writer.
- [ ] Check upstream support for an ephemeral hook source. The documented
  settings override excludes hooks. Never write a workspace or global file to
  simulate a launch override. If a supported form exists, add its case decoder,
  prove no persistent writes or duplicate handlers and flip `LaunchHooks`.
  Otherwise keep `KnownGap(748)` and describe the global consent route in the guide.
- [ ] Run the host, parity and server tests. Commit
  `feat(witty-agents): offer Antigravity hook setup with consent`.
  After landing, close only completed issues. Keep #748 open for any upstream
  limitation and #744 for remaining profile work.
