# Antigravity CLI samples

`agy --version` reported 1.6.1. The examples are handwritten from the
[native hooks reference](https://antigravity.google/docs/hooks/). The CLI reads
`~/.gemini/config/hooks.json`, workspace `.agents/hooks.json` and plugin manifests.
A named group maps event names to arrays of matcher groups with command handlers.
`agy --help` limits `--settings` to settings.json keys. The reference explicitly
excludes hooks in settings.json. There is no documented launch equivalent there.

SessionStart, PreToolUse, PostToolUse and Stop identify hookEventName,
conversationId, rootConversationId and cwd. Child conversations have a different
root id. Other common fields include workspacePaths, transcriptPath,
artifactDirectoryPath, modelName and lastUserInput. The examples omit prompts.
Tool events share toolCall.id, name and args. For run_command, CommandLine is
under args. PostToolUse adds stepIdx, result and optional error.

`agy changelog` describes OSC 7501 title on each state unless brief messages
are selected. The presence lock and SQLite store are described in the
[agent parity spec](../../../../../docs/superpowers/specs/2026-12-19-agent-parity-design.md).
The suite uses hooks only. The OAuth filenames in the root exclusions are
synthetic paths based on names from `strings` on the installed binary.

The generic adapter accepts any nonempty OSC app. The case uses `agy` as a
provisional identifier. The exact app string and the wording of interruption
errors have not been measured in an interactive session. Verify both before
binding the dedicated adapter to these fields. The status title belongs to
the terminal report and is absent from these hook events.
