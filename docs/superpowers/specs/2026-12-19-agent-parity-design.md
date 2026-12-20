# Agent parity: Codex and Antigravity as well supported as Claude Code

Status: for owner approval. Worktree `witty-agent-parity`, branch `plan/agent-parity`.

## Intent

Witty is agent-aware, but today only Claude Code gets the full treatment. Codex (OpenAI, the
ChatGPT agent) has a first adapter (`crates/witty-agents/src/codex.rs`, landed e18a69adc on
2026-12-19): detection by process and profile, a session id from the terminal title matched in
Codex's thread index, and resume. It has no activity panel, no hooks and no built-in profile.
Antigravity CLI (`agy`, Google, the Gemini agent) falls through to the generic OSC 7501 adapter
and gets a status marker and a tab title, nothing more. The owner wants all three
supported to the same level, and wants a test suite that proves it and keeps it true as each CLI
changes.

Success: one parity table, run by `cargo test`, that checks every Claude Code capability against
every adapter; every row passes for all three, or carries a named open issue while its adapter is
being built.

## Goals

- A parity suite in the normal gate (`scripts/check.sh`), driven by recorded, scrubbed samples of
  each CLI's real formats. No live CLI runs, no network, no sign-in.
- A Codex adapter and an Antigravity adapter that pass the suite: detection, title and session,
  activity panel from session files, hooks (launch-time and the global consent dialog), resume,
  a built-in profile, the closing guard.
- One GitHub issue per gap the suite finds, closed by the adapter plans.

## Non-goals

- Live runs of the real CLIs, in the gate or as a script (cost and subscriptions; owner,
  2026-12-19). A later issue may add one.
- Gemini CLI (`gemini`): not installed; `agy` is the Gemini target. A Gemini CLI adapter later is
  one more module and one more sample set.
- Agent control (#136's spawn/wait/result API and MCP server). This work gives #136 the Codex
  adapter it needs (prompt at launch, session files), not the API.
- Removing hooks (#284), multiplexers (#366), crash takeover (#426): agent-neutral issues. Each
  stays as filed; the suite gains their rows when they land.

## Anti-goals

- Vendor checks in shared code: no `match adapter_id` or `if codex` outside an adapter's module
  (standards, ADR-0019). A new agent is a new trait impl.
- A parity table that passes because rows were quietly dropped. A row is only removed with its
  capability, never to make an adapter pass.
- Raw copies of the owner's session files in the repo. The repo is public; every sample is made up
  or scrubbed (no paths under the owner's home, no prompts, no output from private projects).

## What Claude Code gets today (the parity checklist)

Each line is a row of the suite. Today's code is in `crates/witty-agents/src/claude/`. A row
states an outcome the user sees, not Claude's mechanism: "detected when typed by hand" holds for
Codex by any reliable means, not only by a `sessions/<pid>.json` file (decided in review: rows are
outcomes, so a vendor without Claude's identity file is not a permanent gap).

1. **Detection by profile**: a profile with `agent = "<id>"`.
2. **Detection by process**: name, executable path, launchers (`npx`, wrappers, renamed links),
   across all foreground processes.
3. **Detection however launched**: launchers, wrappers and renamed links still detect (Claude
   uses its `sessions/<pid>.json` identity file for this).
4. **Detection by hook event** when no process is named; **by status report** alone (over ssh).
   Order: profile > process > identity file > hook > status.
5. **Status** from OSC 7501 (Claude, Codex and `agy` all print it).
6. **Session id and title**: `AgentOutput::Session`, `AgentOutput::Title` from the agent's files.
7. **Activity panel from files**: shell commands with start, end, exit status, duration and output,
   from the session transcript, with no setup; reset when the transcript restarts; subagent
   commands left out.
8. **Hooks at launch**: a profile launch passes the hooks for that process only (Claude:
   `--settings`), identical to the global entry so each hook runs once.
9. **Global hooks with consent**: the consent dialog, exact file and text shown, backup, unchanged-
   since-read check, read-back, symlink kept, guarded command that does nothing outside Witty,
   marker `witty-server hook`.
10. **Hook events reduce** to the fields the monitor reads; hooks make activity instant.
11. **Resume**: `resume_command(session)` with only a safe id as one argument.
12. **File roots**: the folders the host may read or watch for this adapter.
13. **Built-in profile** ("Claude Code here") and an entry in `KNOWN_AGENTS`.
14. **Closing guard**: an agent behind the shell (`claude &`, Ctrl+Z) is asked about on close.
15. **User docs**: a section in `docs/user/agents.md`.

## What the other two have (recon, 2026-12-19)

**Codex** 0.179.0 (`/usr/bin/codex`, a Node wrapper around a native binary):

- Prints OSC 7501 (the native binary carries the sequence); the generic adapter already sees
  `app = "codex"`.
- Session files: `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<uuid>.jsonl` (`$CODEX_HOME`
  overrides `~/.codex`). Line types include `session_meta` (id, cwd, cli_version), `turn_context`,
  `response_item`, `event_msg`. Shell commands arrive as `event_msg`/`item_completed` items of
  type `CommandExecution` with `command` (argv), `cwd`, `status`, `exit_code`, `duration`,
  `aggregated_output`.
- Titles: `~/.codex/session_index.jsonl` lines `{id, thread_name, updated_at}`.
- Today's `CodexAdapter` (e18a69adc): detection by process (`codex`, not `exec`, `app-server`,
  `--remote`) and profile; `codex` in `KNOWN_AGENTS`; a `## Codex` section in
  `docs/user/agents.md`; session id by matching the terminal title's thread name to one line of
  `session_index.jsonl`; `codex resume <uuid>`. ADR-0019 (same commit) rejects matching a process
  to a thread by working folder: the shared Codex app server can own several threads from one
  folder. The adapter's `file_roots` is all of `$CODEX_HOME`, which includes `auth.json`.
- Rollout files are three folders down (`sessions/YYYY/MM/DD/`) with the start time in the name,
  so the host's `Find` (one exact name, one folder down) cannot locate one even with the id.
- Hooks: `codex features` lists `hooks` stable. Events include `SessionStart`, `UserPromptSubmit`,
  `PreToolUse`, `PostToolUse`, `PermissionRequest`, `Stop`, `SubagentStart/Stop`, `PreCompact`.
  Where Codex reads hook config (a `hooks.json` or `config.toml`) and whether it has a per-launch
  form (`-c key=value` overrides) is NOT MEASURED; plan 1 settles it.
- Resume: `codex resume <id>`.

**Antigravity CLI** (`agy`, `~/.local/bin/agy`, native):

- Prints OSC 7501 (its changelog; `AGY_CLI_OSC7501=on|off`).
- Hooks: plugin `hooks.json` files with `SessionStart`, `PreToolUse`, `PostToolUse`, `Stop`,
  `UserPromptSubmit`; a `/hooks` editor writes a `hooks.json`. A per-launch form exists:
  `--settings` takes a JSON object or file of `settings.json` keys for this session only; whether
  it carries hooks is NOT MEASURED.
- Data lives under `~/.gemini/` (`~/.gemini/antigravity-cli/`, conversations in SQLite and files);
  nothing exists on this machine yet, so its session and transcript formats are NOT MEASURED.
- Resume: `agy --conversation <id>`.

**Tickets**: #709 (Codex activity panel), #136 (Codex adapter for agent control), #105 ("adapters
for other agents"). Nothing for `agy`. #706 (Codex `sandbox:` paths) is closed. #284, #366, #426 are agent-neutral.

## Approaches

1. **One adapter per agent (chosen, owner 2026-12-19).** `codex/` and `antigravity/` modules beside
   `claude/`, each implementing `AgentAdapter` and `AgentIntegration`. What is not vendor-specific
   moves out of `claude/` into shared modules: the guarded hook command, the backup-and-check
   settings writer (gaining a TOML form if Codex needs it), file following. Each vendor's format
   churn stays in its own module. Cost: some repeated monitor state across three adapters.
2. **One table-driven adapter** with a per-vendor descriptor. Least code at first; vendor quirks
   turn into flags and the descriptor into a configuration language. Rejected.
3. **Hooks only** for Codex and `agy`, no file reading. Cheapest; breaks parity (Claude's panel
   needs no consent) and still needs a TOML writer. Rejected.
4. **Live-run harness** beside the fixtures. Rejected for now: needs paid subscriptions per run.

## Design

### The parity suite

- `crates/witty-agents/tests/parity/`, one test binary. A `ParityCase` per adapter bundles the
  adapter, its sample set, and a map from row to `Supported` or `KnownGap(issue number)`.
- Each row is a function over a `ParityCase` that drives the adapter through the public traits
  only (`AgentAdapter`, `AgentIntegration`, `AgentMonitor`, `AgentService`), with the host's
  file answers simulated from the sample set. Rows run for every case.
- A `KnownGap` row must **fail**: the suite asserts the row fails and reports "row R for adapter A
  now passes: remove KnownGap(#N)". That keeps the marks honest in both directions.
- Two marks only. A row a vendor's CLI cannot support today stays `KnownGap(#N)` whose issue says
  so and names the upstream limit; there is no "not offered" mark (anti-goal: rows never quietly
  drop). Builder's call, settled in review.
- The existing Claude-only checks generalise: `witty_core::conformance::{adapter_conformance,
  monitor_conformance}` and `witty_agents::conformance::agent_service_conformance` take the adapter
  id and the launch argv from the case instead of `CLAUDE_CODE_ID` and `claude --verbose`.
- Rows 13 to 15 (built-in profile, closing guard, docs) live outside `witty-agents`. They are checked
  by a small test beside each owner (`witty-config` for profiles and `KNOWN_AGENTS`, the server's
  closing tests, a `scripts/tests` check that `docs/user/agents.md` has a section per known agent),
  each iterating the list of known agents, so a new agent fails them until it is added.

### Samples

- `crates/witty-agents/tests/fixtures/<adapter>/`: transcripts or session files, title indexes,
  hook payloads per event, identity files where the agent has them, and a short `README.md` naming
  the CLI version each was taken from and how it was scrubbed.
- Scenario each sample set covers, the same for all three: a session starts; the agent runs `pwd`
  (passes) and `ls /witty-example-nonexistent` (fails); a long command is interrupted; the
  session is renamed; a subagent runs a command (to be left out); the session restarts (reset).
- Samples are written by hand in each CLI's format, guided by real files on the owner's machine,
  never copied from them. A `scripts/scrub-agent-sample.sh` is not built: hand-written is smaller
  and safer.

### Adapters

- `codex/`: grows from today's `codex.rs` (moved into a module), keeping its title-to-index match
  and resume; never matches by working folder (ADR-0019). Adds detection by hook and status, the
  native binary under `@openai/codex-*/vendor/.../codex`, activity from `CommandExecution` items of
  the thread's rollout file (how the file is found: open question 1), hooks at launch and global,
  and a built-in profile. `file_roots` narrows to `$CODEX_HOME/sessions` and
  `$CODEX_HOME/session_index.jsonl`, so `auth.json` is never readable (my call, security).
- If Codex keeps hooks in `config.toml`, the global integration edits it with `toml_edit`, already
  a workspace dependency (`witty-config`); it parses a foreign format in `witty-agents` the way
  `serde_json` does (standards §2). The consent rules map one to one: exact text shown, backup,
  unchanged-since-read check, read-back, symlink kept, comments and order kept. My call.
- `antigravity/`: adapter id follows the `app` that `agy` prints in OSC 7501 if that is a valid
  id (plan 1 measures it); if not, the adapter gains a trait method naming its status apps. My call.
- `antigravity/`: the same rows. Detection by process, profile, hook and status; title from its
  OSC 7501 status (it reports the conversation title there); session id from the conversation lock
  it holds open (below) or from a hook; resume `agy --conversation <id>`; activity from hooks
  only (its transcript is SQLite with protobuf payloads: no SQLite dependency, no decoding of an
  undocumented format; owner, 2026-12-20). Its activity row is "the panel fills once hooks are on,
  from a profile launch or after consent", and `docs/user/agents.md` says so.
- **Open files as a detection input (owner, 2026-12-20).** `ForegroundProcess` gains the paths of
  the process's open regular files that fall inside the adapter's file roots, read from
  `/proc/<pid>/fd` by `witty-platform` (a capped number of `readlink`s, once per detection, never
  on a PTY or render path). An adapter names the files it cares about; `agy` matches
  `presence/<uuid>.lock`. Platforms without it give an empty list (a trait impl, no `#[cfg]` in
  core logic).
- Both register in the server's composition root beside Claude; `KNOWN_AGENTS` gains `agy`'s id
  (`codex` is already there); built-in profiles "Codex here" and "Antigravity here".
- A short ADR records the extraction of the shared pieces and the per-vendor module rule for
  formats, if review finds ADR-0019 does not already cover it.

## Plans

1. **Parity suite and gap tickets.** Settle the unmeasured formats (Codex hook config and
   per-launch form; `agy` hook payloads, whether `agy --settings` carries hooks, and the `app` it
   prints in OSC 7501; capturing a hook payload may need one short owner-run session with a
   logging hook passed for that session only); write the samples; generalise the
   conformance checks; build the suite with Claude passing every row and Codex and `agy` marked
   `KnownGap`; file one issue per gap row per adapter (preview with the owner first: public text);
   link #709, #136, #105.
2. **Shared pieces and host additions.** Move the guarded hook command, settings writer and file
   following out of `claude/` into shared modules; add the TOML writer if plan 1 found Codex needs
   it; add the bounded dated-folder lookup and the open-files detection input; revise ADR-0019.
   Claude rows stay green; no behaviour change for Claude.
3. **Codex adapter.** Every Codex row to `Supported`; closes #709 and the Codex-adapter part of
   #136.
4. **Antigravity adapter.** Every `agy` row to `Supported`.
5. **Discovered profiles** (below): installed agents and shells become profiles. Replaces the
   built-in "Codex here"/"Antigravity here" profiles plans 3 and 4 would otherwise add; plans 3
   and 4 still add their `KNOWN_AGENTS` entry and docs section.

Plans 3 and 4 are independent once 2 has landed and can run in parallel lanes. Plan 5 needs only
`main`; it finds `agy` once plan 4 registers its adapter.

## Discovered profiles (owner, 2026-12-20)

Witty finds the agents and shells installed and makes a profile for each.

- **Agents:** `AgentAdapter` gains `fn launch_command(&self) -> Option<Vec<String>>` (`claude`,
  `codex`, `agy`; generic: none). Each registered adapter with one is looked up. A future adapter
  is found with no other list. Profile: `"<display name> here"`, `agent = "<id>"`, the command.
- **Shells (Unix: Linux and macOS):** entries of `/etc/shells` whose file name is an interactive
  shell (bash, zsh, fish, nu, pwsh, elvish, xonsh, tcsh, ksh; not sh, dash, ash, rbash,
  git-shell, nologin or other entries), plus `pwsh` and `nu` found on PATH (often missing from
  `/etc/shells`), plus, on macOS, Homebrew's `/opt/homebrew/bin` and `/usr/local/bin`. Duplicates
  (`/bin/zsh` and `/usr/bin/zsh`) are dropped by canonical path. The user's default shell is
  skipped: `Shell` runs it. Profile: the shell's display name (`Bash`, `Zsh`, `Fish`, `Nushell`,
  `PowerShell`, `Elvish`, `Xonsh`, `tcsh`, `ksh`), command its absolute path, icon `>_`.
- **Shells (Windows):** `cmd.exe`, Windows PowerShell, `pwsh`, Git Bash, one per WSL distro
  (`wsl -l -q`). Designed here, built and tested with the Windows port (#21) on the owner's
  Windows agent; the detection is a `witty-platform` trait, so it is one more impl, no `#[cfg]` in
  shared logic. macOS shares the Unix impl and is untested (no Mac).
- **Where and when:** the server asks the user's login shell, the way profiles are launched
  (`$SHELL -l -c 'command -v …'` for the agents' commands and `pwsh`/`nu`), because the server's
  own PATH (a systemd user service here) can lack npm, nvm or bun folders. Off the router thread,
  5-second limit, at server start and when Settings › Profiles opens. A timeout or failure finds
  only what `/etc/shells` lists, and is logged.
- **The server reports, the client writes.** The server sends the client what it found (agents:
  id, name, command; shells: name, path). The client owns `config.toml` writes (as today).
- **No `[[profiles]]` in `config.toml`:** the built-in list is `Shell`, then each installed agent in
  a fixed order (Claude Code, Codex, Antigravity, then any other adapter by id), then the shells
  in the order above. Nothing is written. An agent not installed has no built-in profile.
- **With `[[profiles]]`:** each program found for the first time is appended once through the
  existing profile writer, and a notice names what was added. What was added is recorded in
  `$XDG_STATE_HOME/witty/discovered-profiles.json` (default `~/.local/state/witty/`), keyed
  `agent:<id>` and `shell:<name>`, so a profile the user deletes stays deleted. A program the user
  already has a profile for (same `agent`, or same shell command by canonical path) is recorded,
  not added. Appending never moves the Ctrl+Shift+N places of existing profiles. Several windows
  open at once add each program once.
- Deleting `discovered-profiles.json` makes Witty offer everything again on its next scan.
- `docs/user/settings.md` (`[[profiles]]`) and `docs/user/agents.md` say all this.

## Constraints

- The standards and ADR-0019's consent rules apply unchanged to the new global integrations:
  nothing is written without Add; backup, check, read-back.
- `witty-core` stays pure; the new adapters live in `witty-agents`.
- Nothing blocks a PTY read loop; file reads go through the host's existing `Read`/`Watch`/`Find`
  outputs and caps.

## Left to the builder

- The row API's exact shape, file layout inside `tests/parity/`, and how a simulated host answers
  `Read`/`Watch`/`Find`.
- How a Codex process is matched to its rollout file.
- Whether plan 5 is folded into 3 and 4.

## Decided with the owner (2026-12-19)

- **Codex activity without setup (owner: support it).** Once the thread id is known (title match
  today, or a hook), a new bounded host lookup finds `sessions/YYYY/MM/DD/rollout-*-<id>.jsonl`:
  date folders newest first, a cap on folders and entries read, confined to the adapter's roots,
  the same `O_NOFOLLOW` rules as `Find`. It runs once per new thread id, never per frame. Measured
  here: 7 folders and 194 rollouts; the walk is well under a millisecond in process. Following the
  rollout costs what following a Claude transcript costs, under the host's existing time slices
  (#282): rollouts are 0.66 MB median, 4 MB p90, 97 MB at most (one replay of the largest is
  roughly a few hundred ms of CPU spread across slices; #106 measures it). ADR-0019's "It supplies
  no command text" is revised accordingly.
- **`agy` activity from hooks only; its session id from the conversation lock it holds open**
  (owner, 2026-12-20). See the Antigravity adapter above.
- **Hooks are offered on top** (owner): launch-time and global hooks make Codex's panel instant,
  as they do for Claude.

## Recon: Antigravity data (2026-12-19, a live `agy` session)

- Data under `~/.gemini/antigravity-cli/`. Each conversation is a SQLite database in WAL mode,
  `conversations/<uuid>.db`, whose `steps` rows carry integer step types and binary (protobuf)
  payloads. No documented, file-based transcript exists.
- The running process holds `presence/<uuid>.lock` open (an empty file named by the conversation
  id): a process-to-conversation link, read from the process's open files.
- `settings.json` and `history.jsonl` (`display`, `timestamp`, `workspace`) hold nothing per
  command.
