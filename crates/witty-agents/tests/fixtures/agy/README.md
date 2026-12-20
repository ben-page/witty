# Antigravity CLI samples

`agy --version` reported 1.6.1. The examples are handwritten from the
[native hooks reference](https://antigravity.google/docs/hooks/). The CLI reads
`~/.gemini/config/hooks.json`, workspace `.agents/hooks.json` and plugin manifests.
Tool events use matcher groups. SessionStart and Stop take command handlers directly.
`agy --help` limits `--settings` to settings.json keys. The reference explicitly
excludes hooks in settings.json. There is no documented launch equivalent there.

SessionStart, PreToolUse, PostToolUse and Stop identify hookEventName,
conversationId, rootConversationId and cwd. Child conversations have a different
root id. Other common fields include workspacePaths, transcriptPath,
artifactDirectoryPath, modelName and lastUserInput. The examples omit prompts.
Tool events share toolCall.id, name and args. For run_command, CommandLine is
under args. PostToolUse adds stepIdx, result and optional error. The exit line follows
the native example and the 1.6.1 format string. The interrupted sleep omits its post
and ends with the documented fully idle Stop reason USER_CANCELED. No free-form
interruption message is assumed.

`agy changelog` describes OSC 7501 title on each state unless brief messages
are selected. The presence lock and SQLite store are described in the
[agent parity spec](../../../../../docs/superpowers/specs/2026-12-19-agent-parity-design.md).
The suite uses hooks only. The OAuth filenames in the root exclusions are
synthetic paths based on names from `strings` on the installed binary.

The OSC app is `antigravity` ([upstream status sample](https://github.com/google-antigravity/antigravity-cli/issues/1591)).
The title belongs to the terminal report and is absent from these hook events.
