# Codex CLI samples

`codex --version` reported 0.179.0. `codex features list` showed stable hooks enabled.
The examples use invented values and a subset of the fields. No saved session text
was copied.

## Files

A local JSON-lines scan inspected field names and types, distinguishing subagent
metadata and command status variants. Under `$CODEX_HOME` it found the following.

- `session_index.jsonl` records id, thread_name and updated_at as strings.
  Witty matches the thread part of the terminal title as in `src/codex/mod.rs`.
- `sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl` has a type and payload.
  session_meta has string id, session_id, cwd, timestamp and cli_version.
  A subagent has a parent_thread_id and an object at source.subagent.
- An event_msg with payload.type item_completed has thread_id, turn_id,
  started_at_ms and completed_at_ms. A CommandExecution item has id, command
  (argv), cwd, parsed_cmd, source and status. Completed and failed commands have
  aggregated_output (string), exit_code (integer) and duration (integer secs and
  nanos). A declined command can omit all three. Subagent commands have the same
  shape in their own rollouts.
- Codex 0.179.0 [persists completed items and turn events](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/rollout/src/policy.rs).
  [Command status](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/protocol/src/items.rs)
  has no interrupt variant. A failure with exit 130 stays a failure.
- The interrupted command uses the [exec_command cancellation response](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/core/src/tools/context.rs)
  for the same call ID and a [turn_aborted event](https://github.com/openai/codex/blob/rust-v0.179.0/codex-rs/protocol/src/protocol.rs)
  with reason interrupted for the same turn. The end time has second precision.
  Witty estimates the start from the response's elapsed time.

## Hooks

The [Codex hooks reference](https://learn.chatgpt.com/docs/hooks) lists both
`$CODEX_HOME/hooks.json` (used here) and inline `[hooks]` in `config.toml`.
Both load, and identical registrations can run twice. New definitions require
Codex trust review. With an empty temporary CODEX_HOME the following parsed
successfully. Replacing the array with a string failed validation in hooks.

```sh
codex -c 'hooks.PreToolUse=[{matcher="Bash",hooks=[{type="command",command="true"}]}]' features list
```

This verifies per-invocation parsing only. Hook discovery and execution for this
override still need confirmation. No model session ran.

Common input includes hook_event_name, session_id, nullable transcript_path,
cwd and model. Tool and turn events can include permission_mode and turn_id.
SessionStart adds source. PreToolUse and PostToolUse carry tool_name, tool_use_id
and tool_input (command for Bash). PostToolUse adds tool_response, whose shape
depends on the tool. PermissionRequest carries tool_name and tool_input.
UserPromptSubmit adds prompt. SubagentStart and SubagentStop identify agent_id
and agent_type. SubagentStop also carries agent_transcript_path and, like Stop,
stop_hook_active and last_assistant_message. Compaction hooks identify trigger.

The example Bash response text and the Interrupt event after a pending
command illustrate the intended outcomes. Their exact wire forms were not
captured. Confirm them before relying on response text for an exit status.
