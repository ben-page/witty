# 0019. Agent adapters, status and consent

- Status: Accepted (2026-12-07); superseded in part by 0042 (live config); revised 2026-12-10 (#209, #211); revised 2026-12-13 (#490); revised 2026-12-14 (#283); revised 2026-12-15 (#107); revised 2026-12-16 (#173); revised 2026-12-19; revised 2026-12-20 (#709); revised 2026-12-20 (#748); revised 2026-12-20 (#709, #743); revised 2026-12-27; revised 2026-12-28 (Codex graphics); revised 2026-12-31 (#136); revised 2026-12-31 (#806)
- Date: 2026-12-07
- Deciders: owner, Claude session

## Context
Spec §7.4 wants a per-terminal status (working, needs you, done, failed, gone quiet), an agent-aware tab title and an activity panel. Claude Code reports through three channels: a transcript file under `~/.claude/projects/`, hook commands configured in its settings, and OSC 7501 program status. Other agents will bring their own formats, and v3 plugins (a WASM shim) must be able to supply an adapter. Plan: `docs/superpowers/plans/2026-12-06-v1-agent-subsystem.md`.

## Decision
- **Message-shaped adapters.** `AgentAdapter` and `AgentMonitor` live in `witty-core`. They take `AgentInput` values (file contents, hook payloads, process facts) and return `AgentOutput` values (watch requests, activity, title, session id). Adapters do no I/O and own no threads.
- **Test the same capabilities for every adapter.** Keep vendor formats in the adapter and its parity case. In `crates/witty-agents/tests/parity`, each row must pass for `Supported` and fail for `KnownGap(issue)`. Remove a row only when the capability goes away. Use synthetic samples with documented CLI versions. The suite runs without subscriptions, network access or private session data.
- **One agent host thread** (`witty-agents`) performs the I/O: file reads and 250 ms polling, the hook socket, the settings write. It grants each adapter only the file capabilities it asked for and reaches the router as messages.
- **OSC 7501 is answered in band, in query byte order.** A `7501;?` query is answered before a later `CSI c` in the same feed, so a program's probe sees the capability first. The parser segments the feed at queries.
- **OSC 9/99/777 are parsed only in `witty-term`** and carried as one `TerminalNotification` per event to the window holding the terminal; the Overview plan forwards them. The router forwards at most 10 per terminal per 10 s and drops the rest (D17), because an overflowing client queue drops the whole window.
- **Status reads the shell's command cycle from the ADR-0016 command tracker.** A command that ends with no exit status reads as Done (D14). A running command counts toward Working only once a non-shell foreground process was seen after its start (D15), a guard for shells the scripts don't control.
- **Foreground state costs one ioctl per terminal per poll (R17).** `TerminalIo::shell_pid` is syscall-free; the poll calls `foreground_pid` once and derives "shell in the foreground" as `pid == shell_pid`, with the two exceptions below. A title asks once more, because it belongs to the program in front when it arrives (`Router::before_event`). `ForegroundShell(true)` is fed only on a program-to-shell transition, so a 7501 record printed at the prompt by a builtin survives until the next prompt mark.
  - A terminal started with a launch's command (`Router::spawn_command`) counts as a program in the foreground whatever its pid (R22). The login shell `exec`s the command and keeps the shell's pid, so `pid == shell_pid` would hold for the program's whole life: its bell and OSC 9/99/777 would never raise Needs you (D11), Gone quiet would never fire, and its busy flag would stay false. A server that takes a terminal over (ADR-0037) marks it the same way when the layout saved with it names a launch command.
  - For the same reason the server reports no foreground change when the login shell becomes the agent. While a monitor started for its profile (`ByProfile`) has a foreground its adapter would not detect by process, the agent host looks the identity up again on every tick (2 s) and hands a changed one to the monitor (R22).
  - A program that replaced the shell with `exec` keeps its pid too, and counts as a program in the foreground when two facts hold together (`StatusBoard::shell_owns`): a command the shell marked has not ended, and the process's name is no shell's (`TerminalIo::shell_replaced`). A shell's name is that of the program the terminal was started with, or one of `sh bash dash zsh fish ksh mksh tcsh csh ash nu pwsh elvish xonsh`. The mark alone would count `exec zsh`, whose command never gets its end mark; the name alone, a shell Witty does not know, at its prompt. A process recognised by a program provider counts until it leaves the front (`Router::shell_owns`), because the marks of the shell on the far side of ssh can end the command. What neither tells apart: a shell outside the list (yash, busybox's) started with `exec` from a shell with integration counts as running for the terminal's life, because the old command never gets its end mark.
  - The name is one read of `/proc/<pid>/comm`, made only while the shell's own pid is in front and a marked command runs, so a terminal at its prompt still costs one ioctl. `comm` is readable for setuid programs too.
- **An agent behind the shell counts as running; any other background job does not.** One started with `&`, or stopped with Ctrl+Z, is not in the foreground. While the shell is in front the agent host reads its children, at once and then on every tick (2 s), samples a new child and the members of its process group on three looks at most, and sends `AgentEvent::Background` on a change. A program taking the foreground clears it on both sides, and the shell's return looks again. The busy flags, the Overview's and `Router::running_now` count it; the status, the detected agent and the answer to a held command do not. The host does this, not the router at the close: recognising an agent reads its session file, which can hang on a network home. Other jobs are left out because prompt themes keep helpers in the background for a shell's whole life (powerlevel10k's `gitstatusd`, zsh-async workers), so counting every child would ask at a plain prompt; telling jobs from helpers needs the shell's own job list, a mark Witty does not have (#693).
- **The server decides whether a close asks (#173).** The window sends `CloseUnlessRunning`; in one router turn the server looks at every terminal the close would end (`Workspace::closing_tabs`, `closing_terminal`; the scratch terminal with the last tab), asking each now (`Router::running_now`), and closes them or answers `CloseAsks` and closes nothing. So nothing starts between the look and the close, and a plain close costs no extra message. What counts as running is listed in `crates/witty-server/src/router/closing.rs`.
- **Profiles use launch hooks when available.** Claude Code takes `--settings` for one process. A hand-typed `claude` is read from its transcript, found through `~/.claude/sessions/<pid>.json` (undocumented, used tolerantly) or the project folder. For an adapter with no launch hook option, a matching local process can trigger the global offer even in a profile.
- **Codex graphics are scoped to the command.** The adapter supplies a fixed argv prefix
  `/usr/bin/env TERM_PROGRAM=witty+kitty` for recognized local interactive Codex profile commands
  and includes it in the reviewed resume command for a validated thread. CLI 0.180.0 uses the
  terminal name to select Kitty graphics. The login shell retains the terminal identity from
  ADR-0030. Discovery still looks up `codex`. A prefix is independent of launch hooks, so it
  cannot suppress a global hook offer. User-entered shell commands remain untouched.
- **Codex command results come from local history.** A reviewed global hook can announce a command early while the verified rollout is being followed. Codex 0.179.0 sends plain output without an exit code in PostToolUse (#709). Witty leaves launch arguments unchanged because a command-line hook override can replace user entries or duplicate a global registration (#743). See the [Codex samples and upstream references](../../crates/witty-agents/tests/fixtures/codex/README.md).
- **Antigravity CLI uses native hooks for command activity.** Version 1.6.1 excludes hooks from its settings override. Only Add installs the guarded command in `~/.gemini/config/hooks.json`. Witty pairs root `run_command` events by conversation and tool ID. It never reads the conversation database or decodes protobuf.
  - The OSC app and adapter ID are `antigravity`. Status supplies the tab title, never a resume ID. A local session needs one open `presence/<uuid>.lock` or a root SessionStart hook. Multiple locks or conflicting IDs clear the stored ID. Only a hyphenated hexadecimal UUID can follow `agy --conversation`.
  - The host resamples recognised foreground processes for adapters with accepted open-file folders on each tick and before delivering hooks. A process can open a lock after startup or switch conversations without changing PID.
- **Global writes only after Add, with a backup and an atomic write.** The dialog appears only for an agent detected by process. "Not now" lasts until the server restarts; "Add" and "Never" persist in `agent-consent.json`. A "Never" the store cannot save lasts for the run, and a notice says Witty may ask again after a restart; a failed save of "Added" is only logged. Messages between agents have a question and a store of their own, which can also run an agent's own command: ADR-0022.
  - Add never writes a settings file another user owns or one without its owner's write bit: it refuses after opening the file and before reading or backing it up, and says which.
  - Each adapter proposes a fixed addition. At Add, the server checks the opened settings file against the file stamp from the offer before recomputing the merge. A changed file needs a fresh offer. The writer checks again before replacing the file.
  - Witty's global hook entries are matched by their exact command and stale ones are replaced; the user's entries are kept (R14).
  - A stored "Added" whose hooks are missing (stale path, user removed them) asks again and never rewrites silently (R15).
  - Add is honoured only as the answer to a question asked in this server run and not yet answered; "Not now" and "Never" only ever ask less, so they count either way.
  - A write that reads back without the integration is undone only while the file still holds Witty's bytes: the original goes back, or a file Witty created is removed. A file another writer changed meanwhile is left alone, and the notice says which happened.
- **The hook transport (D3).** The hook command is `<witty-server> hook <adapter-id>`: the named adapter reduces the payload (`AgentIntegration::reduce_hook`) and the client sends one JSON line, `{"terminal":…,"adapter":"<adapter-id>","process":{"pid":…,"start_ticks":…},"event":{…}}`, to `$XDG_RUNTIME_DIR/witty/hooks.sock` (peer uid checked). Claude Code registers asynchronous handlers. Antigravity uses native command handlers. The host delivers a line only to a monitor of the adapter it names. An unknown or invalid id sends nothing. `process` is the client's nearest ancestor that is not a shell, the agent process that ran the hook. The line has none where that cannot be read. Codex's shared app server runs the hooks of all its threads with the environment of the terminal that started it, so a Codex hook shows a Codex in its terminal only when that terminal's foreground process ran it.
  - The global form is the D12 guard, `sh -c '[ -n "$WITTY_HOOK_SOCKET" ] && [ -x "<abs path>" ] && exec "<abs path>" hook <adapter-id>; exit 0' 'witty-server hook'`, so a `claude` outside Witty, or after Witty is uninstalled, is unaffected. The trailing string is sh's `$0`, a marker that identifies Witty's entries.
  - A bare `hook` (an entry written before commands named their adapter) means Claude Code: it reduces through that adapter and sends a line naming `claude-code`. Such an entry is stale: a stored "Added" asks once to update it.
  - A line with no `adapter` is still delivered as before, for hook clients from builds before the id (an older `witty-server` at another path).
  - `<abs path>` is the server's own executable. After an upgrade in place Linux reports it as `<path> (deleted)`; the mark is stripped when a file exists at `<path>`, and otherwise no hook command is built: no launch plan and no consent offer, rather than hooks naming a file that is gone (R23).
  - A hook socket that cannot be bound leaves the agent host running without hooks; transcripts still feed the activity.
- **`serde_json` in `witty-agents` (D9).** Standards §2 now allows it there, to parse foreign formats. `witty-core` stays free of serde.
- **A reopened session starts its profile (D13).** A record keeps the profile name; the client resolves it to a `LaunchSpec` and sends it in `ReopenClosed.launch`. A missing profile reopens the default shell with a notice. This replaces ADR-0016's "A reopened session starts the default shell".
- **Activity reaches a window in batches (R26).** The host collects one step's activity for a terminal into one event (a replayed transcript of thousands of commands included), and the router answers it with one `Activity` message of the changed entries, each once, as the log keeps them (at most `MAX_ACTIVITY_ENTRIES` per message). One message per command could overflow a client's 4096-message queue and drop the window.
- **The panel and the markers never reflow terminals needlessly.** A terminal's activity panel opens automatically only after a detected agent has activity, its panel preference permits it and the pane has room. The settings catalogue associates a separate preference with each supported adapter ID. A Codex panel must leave 100 columns for the CLI's own split view. This uses the adapter ID already in the terminal view, so profiles and interactively started agents behave alike. Every tab reserves the status marker's width whether one shows or not (R25), so a marker appearing never moves a wrapped tab row.
- **Tab title (D10, R19).** The agent step uses only the agent's session name; the adapter's display name never appears in the title. Order: custom title, session name, OSC 7501 `title`, OSC 0/2, folder.
- **Security rules the host enforces.** Session ids must be safe file stems (`[A-Za-z0-9_-]`, no leading `-`). Claude Code transcript watches must resolve inside `projects/` (no `..`). Each adapter validates ids again when building its resume command (ADR-0034). Claude Code accepts safe file stems and passes `--resume=<id>`. Codex accepts only a hyphenated hexadecimal UUID as the positional argument to `codex resume`.
  - A local Codex CLI using the server's Codex home can read only `$CODEX_HOME/session_index.jsonl` and files under `$CODEX_HOME/sessions`. A full title can select a unique indexed thread name. Clear the id saved from a title when the match is lost or ambiguous. A SessionStart hook can supply the id only when that CLI itself ran it, and gives way to another terminal whose title selects the same thread. Neither a hook nor a status report grants file access.
  - Search once per selected id with `FindNested` for `YYYY/MM/DD/rollout-*-<id>.jsonl`. Only an empty result permits another lookup, once on title confirmation and at most twice on matching Bash hooks. This covers a session announced before its file exists without polling the directory tree. Require a unique valid path and matching root thread metadata. Never match by working folder. A directory and the shared Codex server can each have several threads.
  - Every monitor read and watch is confined to its adapter's `file_roots`, read once at start. The path is normalised lexically (`.` and `..` resolved without touching the filesystem) and compared by component, and the normalised path is the one opened. A read outside every root answers `FileMissing`; a watch outside is not started. An adapter with no roots reads nothing.
  - Every monitor read and watch (transcripts, pidfiles) opens its path once with `O_NOFOLLOW | O_NONBLOCK` and checks what it opened with `fstat`, and Find opens its folder the same way and each child folder `O_DIRECTORY | O_NOFOLLOW`; folders are never listed for a monitor. A symlink in the last component is never followed, and a FIFO swapped in never stalls the host thread.
  - `FindNested` looks exactly `depth` folders below the search root for regular files whose names end in the requested suffix. The root must be absolute and within the adapter's `file_roots` after normalisation. Depth must be in `1..=4` and the suffix must be nonempty and contain neither `/` nor NUL. Invalid requests get an empty `FoundNested` answer. The host follows no symlinks in any component. On Linux and macOS the root's ancestors need only search permission. The host visits child folders in descending name order (newest dates first) and returns matches in discovery order. It stops at `MAX_FIND_ENTRIES = 16_384` entries across the entire search (including nonmatches, excluding `.` and `..`) or `MAX_FOUND = 8` paths, so a search can miss a match.
  - At startup the host accepts only absolute folders named in `open_file_dirs` that fall within the declaring adapter's `file_roots` after normalisation. With no accepted folders the host skips descriptor sampling. On Linux the host reads at most `MAX_FDS_READ = 1024` links in `/proc/<pid>/fd` per process sample and shares at most `MAX_OPEN_FILES = 16` paths with the adapters in `ForegroundProcess::open_files`. Only regular files directly in the accepted folders qualify. The host skips deleted or unverifiable paths, follows no symlink in any target path and reads no file contents. Search permission suffices even on the containing folder. The snapshot can go stale because a descriptor can close or its target can change between reading the link and checking the path.
  - The user's settings file is read and written through its symlink (dotfiles often keep it elsewhere), still opened `O_NONBLOCK` and checked by `fstat`.
- **Scope kept out.** Subagent commands (D7) and tool calls other than Bash are not in the panel. The scratch terminal has status but no panel (D16).

## Alternatives considered
- **Adapters doing their own I/O.** Rejected: untestable without a filesystem, and a WASM shim could not be sandboxed.
- **inotify through `notify`.** Rejected: a new dependency, platform backends, and a handful of watched files is cheap to poll. Wrong if the 250 ms poll measures as costly.
- **The in-band `terminalSequence` hook transport.** Rejected: the hook must be synchronous, so Claude waits for a process start per tool call, and it relies on a less established field. It would work over ssh.
- **Storing the whole launch in the session record.** Rejected: it would freeze a stale command and env, and the server keeps no profile table (ADR-0016).

- **The window deciding from the busy flags.** It did until 2026-12-16: the flags are up to 500 ms old, so a program just started ended unasked. Asking first and then closing costs a round trip on every close and leaves a race; polling faster costs idle time and leaves a gap.
- **Shell names from `/etc/shells`.** Rejected: it lists paths, misses Nix shells, and is one more file to read.

## Consequences
- A WASM shim implements `AgentAdapter` and `AgentMonitor`, and `AgentIntegration` only if it offers a global integration (optional: `AgentAdapter::integration` defaults to none); the host grants file capabilities within the declared `file_roots`.
- The wire is protocol 8 (status, activity, consent, `ReopenClosed.launch`); 6 is `CursorShape::Unset` and 7 workspaces and
  git context.
- The router wakes every 500 ms while terminals live; the status poll and the output-activity bump are unmeasured (performance wave).
- A burst of more than 10 notifications per terminal per 10 s loses the excess.
- A long loop of shell builtins never shows Working (D15).
- An `exec`ed program is not seen without shell integration, nor when it replaced the shell before this server took the terminal over: no mark says a command began.
- A terminal at its prompt costs the agent host one folder read per tick, plus one file per thread of its shell. Measured with 30 terminals, each a shell in front with one `sleep` child and nothing else behind it, over 30 s in three runs of a release build: the host's thread used 4.8 to 5.8 ms of CPU, and the whole process 37.0 to 37.6 ms against 34.0 to 36.3 ms before the look was added.
- A child of a shell costs more while it is new, and again after each program that was in front. The members of process groups are found by reading every process of the system, about 3 ms with 720 processes (release build). All shells looked behind on one tick share one such read, and after three looks at a child there is none for it.
- An agent behind the shell that no look recognises within about 4 s (`npx` still downloading it) is missed until another program has been in front. A kernel without `CONFIG_PROC_CHILDREN` shows none.
- If the agent host stops after an internal error, a terminal whose flag says that an agent runs behind its shell keeps it until a program has been in front.
- The server reads `[status]` once at start; changing it needs a restart.
- A reinstall that moves the server binary costs one re-ask of the consent dialog.
- A profile whose command is itself a shell (`bash`) reads as a program in the foreground: its bell raises Needs you and its busy flag is set (R22).
- An agent's panel appears at its first command, not at detection (R24); every tab is 14 pt wider (R25).
- A `projects` folder under Claude's config folder that is itself a symlink is not searched; the encoded folder's transcript is still watched through it.

## Revisions

- 2026-12-10 (#209). In Decision, the hook command and JSON line gained the adapter's ID so
  the right adapter could reduce the payload. Bare hook commands kept working for Claude Code.
  The previous transport rule and global command were

  > - **The hook transport (D3).** The hook command is `<jetty-server> hook`: it reduces the payload and sends one JSON line to `$XDG_RUNTIME_DIR/jetty/hooks.sock` (peer uid checked), registered `async` so Claude never waits.
  >   - The global form is the D12 guard, `sh -c '[ -n "$JETTY_HOOK_SOCKET" ] && [ -x "<abs path>" ] && exec "<abs path>" hook; exit 0' 'jetty-server hook'`, so a `claude` outside Jetty, or after Jetty is uninstalled, is unaffected. The trailing string is sh's `$0`, a marker that identifies Jetty's entries.
- 2026-12-10 (#211). In Decision, "Security rules the host enforces" confined reads and watches
  to each adapter's declared roots so a monitor could not inspect arbitrary paths. The port
  no longer offered a resume command. Its previous resume rule read

  > The resume command is `--resume=<id>`, never a separate argv (R12).

  In Consequences, a shim needs the optional integration trait only for global integration and
  gets file access only inside those roots. The previous wording was

  > - A WASM shim implements the two traits; the host grants file capabilities.
- 2026-12-13 (#490). Decision, "Security rules the host enforces", replaced: "Resuming a session is not built; when it
  is, the id goes as `--resume=<id>`, never a separate argv (R12)." Why: ADR-0034 built the resume
  (`AgentAdapter::resume_command`), as this rule asked.
- 2026-12-14 (#283). The Claude Code monitor finds its transcript with one `Find` instead of listing folders, and
  `Read` of a folder answers `FileMissing`. Decision, "Security rules the host enforces", replaced: "Every monitor
  read and watch (transcripts, pidfiles, folder listings) opens its path once with `O_NOFOLLOW | O_NONBLOCK` and
  checks what it opened with `fstat`. A symlink in the last component is never followed, a FIFO swapped in never
  stalls the host thread, and a folder is listed from the handle that was checked." Consequences, replaced: "A
  `projects` folder under Claude's config folder that is itself a symlink is not listed (the fallback scan); the
  encoded-folder lookup still reaches transcripts through it." Why: one Find answers what up to 1026 folder reads did,
  and no monitor needs a listing any more.
- 2026-12-15 (#107). Decision, "Global writes only after Add", extended; the bullet used to end: "Not now" lasts
  until the server restarts; "Add" and "Never" persist in `agent-consent.json`. It now also says what an unsaved
  "Never" does, and a new sub-bullet says Add refuses a settings file another user owns or one without its owner's
  write bit. Why: a "Never" that failed to save asked again after a restart with no word why, and a read-only file or
  another user's is not Witty's to change.
- 2026-12-16 (#173). Decision, "Foreground state costs one ioctl per terminal per poll", replaced: "the poll calls
  `foreground_pid` once and derives "shell in the foreground" as `pid == shell_pid`." It now names two exceptions: a
  launch's command, which now also covers a terminal taken over, and a program that replaced the shell with `exec` (two
  new sub-bullets: the rule, and when the name is read). Consequences gains what `exec` still misses. Why: a program
  started with `exec`, and a profile's program after an upgrade or a crash, looked like the shell, so closing it did not
  ask, it never showed Working, and an `exec`ed agent was not detected. Decision also gains "An agent behind the shell
  counts as running", and Consequences its cost, what it misses and what an agent host that stops leaves. Why: closing
  the terminal of an agent started with `&` or stopped with Ctrl+Z ended it without asking. Decision gains "The server
  decides whether a close asks" and Alternatives two entries. Why: the window's flags were up to half a second old.

- 2026-12-19. Decision, "Security rules the host enforces", replaced the following rule because Codex accepts
  its thread id as a positional argument. Requiring a UUID prevents the argument being read as an option.

  > Resuming a session (ADR-0034) passes the id as one argument, `--resume=<id>`, never a separate argv, and only for a safe id (`AgentAdapter::resume_command`).

- 2026-12-20 (#709). In Decision, "Security rules the host enforces", a known Codex thread id lets the
  monitor find its command activity in a dated rollout. A process's open lock file can identify its
  session without reading the file. The previous transcript rule and Codex rule were

  > Transcript watches must resolve inside `projects/` (no `..`).

  > - For a foreground local Codex CLI, the monitor watches only the server's Codex session index. A title sampled at the status poll can select a unique indexed name. It supplies no command text. If the match is lost or ambiguous, clear the saved id. A directory and the shared Codex server can each have several threads.

- 2026-12-20 (#748). In Decision, Antigravity needs a global offer even for profiles because its launch override excludes hooks. An edit while the dialog is open invalidates the offer so Add cannot apply to a replacement file. The previous text was

  > - **Transcript first; hooks per process for profiles.** Launched agents get hook settings through `--settings`, so no global file changes. A hand-typed `claude` is read from its transcript, found through `~/.claude/sessions/<pid>.json` (undocumented, used tolerantly) or the project folder.

  > - The server recomputes the merge from the current file at Add; the addition is fixed per adapter.

  > - **The hook transport (D3).** The hook command is `<witty-server> hook <adapter-id>`: the named adapter reduces the payload (`AgentIntegration::reduce_hook`) and the client sends one JSON line, `{"terminal":…,"adapter":"<adapter-id>","event":{…}}`, to `$XDG_RUNTIME_DIR/witty/hooks.sock` (peer uid checked), registered `async` so the agent never waits. The host delivers a line only to a monitor of the adapter it names. An unknown or invalid id sends nothing.

- 2026-12-20 (#709, #743). In Decision, “Security rules the host enforces”, an empty result can be retried on new evidence because SessionStart may arrive before Codex creates its rollout. The previous rule was

  > - For a foreground local Codex CLI, the monitor watches the server's Codex session index. A title sampled at the status poll can select a unique indexed name. If that match is lost or ambiguous, clear the id saved from the title. For each new thread id known from a title match or a hook, the monitor may use `FindNested` once under `$CODEX_HOME/sessions` to find `YYYY/MM/DD/rollout-*-<id>.jsonl` and follow it for command activity. Never match by working folder. A directory and the shared Codex server can each have several threads.

- 2026-12-27. In Decision, opening Claude Code activity could shrink Codex below its native preview threshold in another pane. Each supported agent now has a separate preference. The previous text was

  > - **The panel and the markers never reflow terminals needlessly.** A terminal's activity panel opens by default only once it has a detected agent, at least one activity entry, and `open_for_agents` set (R24): an agent detected by its status app alone (any program printing OSC 7501 `app=`, or a `claude` over ssh) has no activity source, and an empty panel would only take width from the terminal. Every tab reserves the status marker's width whether one shows or not (R25), so a marker appearing never moves a wrapped tab row.

- 2026-12-31 (#136). In Decision, "Global writes only after Add", a pointer to ADR-0022 was added, which amends this consent for messages between agents. No text was replaced.

- 2026-12-31 (#136). In Decision, a hook line says which process ran the hook. `WITTY_TERMINAL_ID` alone gave the terminal that started Codex's shared server the threads of other terminals, and their messages. The previous text was

  > - **The hook transport (D3).** The hook command is `<witty-server> hook <adapter-id>`: the named adapter reduces the payload (`AgentIntegration::reduce_hook`) and the client sends one JSON line, `{"terminal":…,"adapter":"<adapter-id>","event":{…}}`, to `$XDG_RUNTIME_DIR/witty/hooks.sock` (peer uid checked). Claude Code registers asynchronous handlers. Antigravity uses native command handlers. The host delivers a line only to a monitor of the adapter it names. An unknown or invalid id sends nothing.

  > - A local Codex CLI using the server's Codex home can read only `$CODEX_HOME/session_index.jsonl` and files under `$CODEX_HOME/sessions`. A full title can select a unique indexed thread name. Clear the id saved from a title when the match is lost or ambiguous. A SessionStart hook can supply the id. Neither a hook nor a status report grants file access.

- 2026-12-31 (#806). In Decision, "Foreground state costs one ioctl per terminal per poll", database clients are recognised too, so the rule is no longer about ssh alone. The previous text was

  > A process recognised as ssh counts until it leaves the front (`Router::shell_owns`), because the marks of the shell on the far side can end the command.
