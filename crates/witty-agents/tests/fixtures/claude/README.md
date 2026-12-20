# Claude Code samples

`claude --version` reported 2.1.353. The parity data is handwritten. All identifiers,
commands, times, output and paths are synthetic.

- `sessions/<pid>.json` uses a numeric pid and decimal-string procStart, a sessionId
  and cwd. See the process checks in `src/claude/pidfile.rs`.
- `projects/<encoded cwd>/<sessionId>.jsonl` follows the examples here in
  `bash.jsonl`, `names.jsonl` and `sidechain.jsonl`. Assistant tool_use blocks have an
  id and input.command. User tool_result blocks refer to tool_use_id. The top-level
  toolUseResult supplies stdout, stderr and interrupted. The timestamp is UTC.
  isSidechain excludes subagent messages. A custom-title line carries customTitle.
- The [hooks reference](https://code.claude.com/docs/en/hooks) describes
  `settings.json` and the launch settings object. Both group command handlers by
  event and matcher. SessionStart supplies session_id and cwd. The fallback example
  deliberately omits transcript_path so no transcript watch supersedes tool hooks.
  Bash PreToolUse and PostToolUse share tool_name, tool_use_id and tool_input.command.
  PostToolUseFailure adds error and is_interrupt. See the reduction and registration
  code in `src/claude/hooks.rs`.
