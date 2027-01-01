# Agents

Witty shows what each terminal is doing with a status marker on its tab and in the
[Overview](notifications-and-tray.md#the-overview). For a coding agent such as Claude Code it also names the tab after
the agent's session and lists the shell commands the agent runs in an activity panel beside the terminal.

## Launch profiles

Open Settings > Profiles after installing an agent. Witty checks your login shell’s PATH at server startup
and whenever you open that page. The built-in menu starts with `Shell`, then installed agents such as
`Claude Code here` and `Codex here`, then other shells. With no configured profiles, this leaves your file untouched.

If you already have `[[profiles]]`, Witty appends new programs once and tells you which it added. Existing shortcut
positions stay the same. A custom name works too. For example, a profile named `cc` with `agent = "claude-code"`
already covers Claude Code. Witty remembers these programs so deleting a profile is permanent until you
[reset discovery](settings.md#profiles).

## Passing a screenshot to an agent

**Ctrl+V** sends the key to the foreground program. An agent with its own image paste shortcut needs
access to the clipboard on the machine where it runs. **Ctrl+Shift+V** and **Shift+Insert** paste text.
Pasting a screenshot path sends the path as text. An image-only clipboard supplies no path.
Codex 0.179.0 lists `-i` in `codex --help` for an image file supplied with the initial prompt.
For example, `codex -i "/path/to/screen shot.png" "Describe this screen"`.

## Viewing images in Codex CLI

The **Codex here** profile automatically sets `TERM_PROGRAM=witty+kitty` for Codex
and its child processes. Codex CLI 0.180.0 checks the terminal name before sending
[Kitty graphics](inline-images.md) for the sidebar and transcript. The hint also applies
to a profile with `agent = "codex"` when Witty recognizes a direct local interactive CLI
command, and to the resume command Witty builds for a saved thread.

Shell tabs keep `TERM_PROGRAM=witty`. If you type `codex` yourself or use a custom wrapper
and see “Image preview unavailable in this terminal”, try this for one launch.

```sh
env TERM_PROGRAM=witty+kitty codex
```

Keep the hint out of global shell settings. For a [Witty image preview](links.md#preview-an-image)
you can also Ctrl+click a PNG or JPEG link. HTML visualizations need a
[document link](links.md#open-a-local-html-document).

## Status markers

| Marker | Status | Means |
|---|---|---|
| amber dot | Needs you | A program is waiting for you: a question, a permission, a sign-in. |
| red dot | Failed | Work failed. |
| green dot | Done | Work finished. |
| tan ring | Gone quiet | A program printed for a while, then stopped. It may be waiting. |
| blue ring | Working | Something is running. |
| small grey dot | New output | Output arrived while the terminal was out of sight. |
| none | Idle | Nothing to show. |

Every tab is a bordered pill with its status marker on the left. **Help › Tab markers** (also in the tab's context
menu) lists the markers, and hovering a tab shows each pane's status in words, with the program's message if it sent one. A tab shows the loudest status of its terminals, in the order of the table:
Needs you is the loudest, New output the quietest. Every tab keeps room for a marker, so a marker appearing never
moves your tabs.

Looking at a terminal clears Done, Failed and New output: it must be on screen in a focused window, or in the
Overview's preview for about a second. Typing into a terminal clears a Needs you that came from a bell or a
notification.

### Progress

A thin bar under the tab title shows progress from the first pane that reports any. In Overview each terminal
has its own bar. The status marker stays visible when a program needs your attention. Blue
means running, amber means paused and red means an error. Dashes mean the program didn't give
a percentage.

Witty reads [OSC 7501](https://www.superlogical.com/rex/docs/build/program-status) progress for
working and blocked tasks. A blocked task takes priority. For tasks with the same status the most
recent report wins. Programs can also use OSC 9;4 for standalone progress. A new program status
report replaces standalone progress. A full reset or the shell returning clears the bar.

## How Witty decides a status

- **The program says so.** Programs that support OSC 7501 report their own status: working, done, blocked (Needs
  you), failed or idle. Claude Code does. A program's Working and Needs you reports are dropped when your shell is
  back in the foreground. A full terminal reset (`reset`, `ESC c`) drops every status a program reported.
- **Needs you** also comes from a bell, or from a program's own desktop notification (OSC 9, 99 or 777), while a
  program other than your shell is in the foreground and it has sent no status report of its own.
- **Working** also comes from a command that has run for 10 seconds with a program in the foreground, and ends when
  your shell is back in the foreground, even for a moment between two programs of one command line (`a && b`):
  Working then returns once the next program has run for 10 seconds.
- **Done** and **Failed** also come from the end of such a Working command: Failed when it exits with an error, Done
  otherwise. Witty sees commands start and end through [shell integration](shell-integration.md).
- **Gone quiet** comes from a program, not your shell, that printed for at least 2 seconds and then printed nothing for
  30 seconds. A pause of more than 2 seconds ends the stretch of printing, so a program that prints
  only now and then never goes quiet.
- **New output** comes from any output while the terminal is not on screen.

When several apply, the loudest shows. The three times are settings: `[status]` in [settings](settings.md#status). A
change applies at once, to every terminal.

Some cases these rules miss: a program started with `exec` looks like your shell when
[shell integration](shell-integration.md) is off, and a long loop of shell builtins never shows Working.

### At a remote prompt

`ssh` and `mosh` stay in front for as long as you are connected, so other rules apply while you can type at their
prompt:

- **An idle prompt shows no status**, however long you stay connected.
- **Working** starts after 10 seconds of steady output, with no pause longer than 2 seconds. It ends when you type,
  or turns into **Gone quiet** after 30 seconds of silence.
- **Disconnecting shows neither Done nor Failed**, because `ssh` ends with the result of your last remote command.
  The exception is an error of its own, such as a lost connection: if `ssh` exits with code 255 after 10 seconds or
  more, the tab shows Failed. This needs [shell integration](shell-integration.md).
- Status reports, bells and notifications from the host work as they do for a local program.

A single remote command (`ssh build-box make`), a tunnel (`ssh -N`) and `ssh` with its input from a file or a pipe keep
the rules for local programs.

### At a database prompt

The prompt of a [database client](#in-a-database) follows the same rules, also when the tab can't name the database:

- **An idle prompt shows no status.** Working needs 10 seconds of steady output here too, so a long query that prints
  nothing until it ends doesn't show Working.
- **Quitting shows neither Done nor Failed**, whatever the client's exit code is.

A client that runs something and ends (`psql -c`, `mysql -e`, `sqlcmd -Q`), or takes its input from a file or a pipe,
keeps the rules for local programs.

## The tab title

A tab is named, in this order: the title you gave it (Rename Tab), the agent's session name, the title the program
reports in OSC 7501, the window title the program sets, then the folder.

### On another machine

While `ssh` or `mosh` is in front, the tab says which host it is on. The host comes first, as you typed it but without
the user name and port. It is the last part to be cut on a narrow tab, and the tooltip shows it in full. The title set
on the host follows, as in `build-box · htop`; it can also be a remote agent's session name. Without one, the tab says
`build-box`. A title you gave the tab stays as it is. When you disconnect, the tab gets its local name back.

- **The name is where the command first connected.** A second `ssh` typed on that host doesn't change it.
- **A script you type at the shell can hide `ssh`.** If it works for more than a second before it starts `ssh`, Witty
  doesn't recognise the host. If it is quicker, Witty does only when the script starts `ssh` with `exec`.
- **Witty misses `ssh` inside `tmux`** or behind another command in a pipeline, so the tab doesn't name the host.

The tab also [hides the local branch](workspaces.md#branch-label-and-repo-marker), and the
[Overview](notifications-and-tray.md#the-overview) groups terminals by host.

### In a database

While `psql`, `pgcli`, `mysql`, `mariadb`, `sqlcmd` or `sqlite3` is in front, the tab says which database it is on, then
the program. The Overview groups these terminals too:

| You type | The tab says | Heading in the Overview |
|---|---|---|
| `psql staging` | `staging · psql` | `staging (psql)` |
| `psql -h db-1 staging` | `staging@db-1 · psql` | `staging@db-1 (psql)` |
| `psql -h db-1` | `db-1 · psql` | `db-1 (psql)` |
| `sqlite3 data/app.db` | `app.db · sqlite3` | `app.db (sqlite3)` |
| `mysql -u root` | `mysql` | none: it stays with its worktree |

**Keep passwords off the command line.** The tab's name leaves out a password in an option (`mysql -psecret`) or in a
URL, but with shell integration Witty also saves the whole line of a running command for
[Re-run](shell-integration.md#re-run), with the password in it. The name itself can show a password when the client
reads it as a database or a host:

- the word after `-p` and a space in `mysql`, or after `-W` in `psql` and `pgcli`;
- the rest of a password with a space and no quotes, or with a plain comma in a URL;
- any other word that stands where a database or a host belongs.

Leave the password out, as in `mysql -p staging`, and type it when the client asks.

- **The name is what the command line says.** Changing the database later, with `\c` or `use`, doesn't change it.
- **Without a clear name, the tab says only the program,** and keeps its folder and branch. The usual reasons:
  - The command names no database and no host, for example because a configuration file or the environment chooses them.
  - The database's name has a space, or anything but letters, digits and `_ - . $ +`. For `sqlite3` this goes for the
    folders in the path too, but spaces are fine when the file ends in `.db`, `.db3`, `.sqlite` or `.sqlite3`.
  - The command looks mistyped: it has a word too many, or an option that Witty doesn't know.
  - A PostgreSQL URL has a `=`, also as `%3D`, a `#` or another special character in its password.
- **Your shell may show what you typed for a moment.** If it puts the whole command line in the title, the tab shows
  that, with any password in it, until Witty sees the client, usually within half a second. Witty then drops a title
  with the client's name in it, so it doesn't come back when the client ends and Recently Closed doesn't keep it. A
  title that has only your own alias for the client stays.
- **`pgcli` can lose its name**, because Witty recognises it only until it has connected. This happens after Ctrl+Z and
  `fg`, or when Witty's server restarts. The tab then shows Working like any local program.
- **Witty misses a client** started through `sudo`, in a container or inside `tmux`. That tab shows Working too.

## The activity panel

The activity panel lists the shell commands a detected agent runs, one row each: a mark (✓ passed, ✗ failed, ⋯
running, ■ interrupted), the command's first line and how long it ran. The newest is at the bottom, and the list
follows it unless you scroll up. Click a row to show its output; drag across the output to select it (hold the
pointer above or below it while dragging to keep scrolling; the farther, the faster), and **Ctrl+Shift+C** (`copy`) or
Edit › Copy copies the selection. Ctrl+C still goes to the program in the terminal. **Escape**, or a press elsewhere on
the panes, ends the selection; a press on the menu bar or the tab bar keeps it.

- **The panel starts closed.** Once the agent in the focused pane runs a shell command, click
  **N commands** in the menu bar to open or close it. The count disappears if the bar runs out of room.
- **Show or hide it** with Pane › Activity panel, **Ctrl+Shift+Y** (`toggle_activity_panel`), or the
  right-click menu of a tab or pane. Witty remembers your choice separately for Claude Code, Codex and
  Antigravity across windows, reattaches and restarts. Change these choices in
  [Settings → Agents](settings.md#activity_panel). A saved layout can override the choice for one pane.
  A shell's toggle affects only that terminal in this window.
- **Side and width** are shared. Set `[activity_panel]` `side` and `width_px`, or drag the panel's edge.
  Witty hides the panel if it would leave fewer than 20 columns for the terminal, or 100 for Codex.
  Widen the pane to show it again.
- The panel lists shell commands only, not file edits, reads or other tool calls, and not the commands of an agent's
  subagents. The scratch terminal has a status but no panel.

## Messages between agents

Claude Code and Codex agents in different terminals can write to each other and answer. You ask one of them, in your own
words, and name the other by its tab:

> Ask "Price API" which fields it returns, and tell me what it says.

This is off until you [turn it on](#turning-messages-on-and-off) for each kind of agent. The other agent is told that a
message is waiting, and reads it itself. Each agent keeps its own permissions: a message never answers a permission
prompt, and it is marked as coming from an agent, not from you.

An idle agent starts a turn for the message at once. One that is working takes it after its turn. What you have typed at
its prompt stays there and isn't sent, and an open permission prompt stays open. If you stop a Codex turn with **Esc**,
Codex takes the message after its next turn.

After 6 messages between two agents without you, Witty asks you before the next one. The question opens in the terminal
of the agent that wants to send, with **No** chosen, and waits as long as you need. The Overview lists that terminal
under **Needs you**, and [notifications and the tray](notifications-and-tray.md) show it like anything else that needs
you.

- **Yes** sends the message and starts the count again.
- **No** and **Esc** stop the messages between the two. They go on when you next press Enter in that agent's terminal,
  or choose **Allow messages** on the Messages page.

If the other agent exits or its terminal closes meanwhile, the question goes away and the message isn't sent.

Pressing Enter in either agent's terminal also starts the count again. Change the number with
[`pause_after`](settings.md#agent_messages).

### Reading the messages

**Beside the terminal.** Once an agent has sent or received a message, click **N messages** in the menu bar. The
[activity panel](#the-activity-panel) opens on **Messages**, with what this agent wrote (**To**) and received (**From**).
The buttons at its foot are **Stop messages with** the other agent, and **Turn off messages here**, which takes this
terminal out of the agents' list until you turn it on again. **Commands** and **Messages** at the top of the panel switch
between the two.

**All of them.** The Overview's **Messages** page lists every conversation, the one with the newest message first. Open
it with the **Messages** tab in the [Overview](notifications-and-tray.md#the-overview), with **Agent Messages** in the
command palette, or with a shortcut of your own (`agent_messages`, see [Keyboard](keyboard.md)).

- **Read a conversation.** Click it, or choose it with **Up** and **Down**; its messages show beside the list. In a
  narrow window click it or press **Enter** to open it, and **All conversations** goes back. Drag across a message to
  select its text.
- **Search** looks in the agents' names and in the text of the messages.
- **Stop messages** ends the messages between the two agents until you choose **Allow messages**. A question that is
  already open stays open, but **Yes** then sends nothing.
- **When Witty asks whether two agents may go on**, the conversation says so. The **Go to** button, or **Enter**, closes
  the Overview and shows the terminal with the question.
- **The buttons at the bottom** show whether messages are on for each kind of agent. Click one to turn them on or off.
- An agent that can't receive messages yet is listed under the conversations, with the reason.

**Waiting** beside a message means that the other agent has not been told about it yet, **Notified** that it has, and
**Read** that it has read it. While a Codex session has yet to read a message it was told about, later ones stay at
**Waiting**: it reads them all at once, without a turn for each. **Discard** takes back a message that is not read.
**Not delivered** comes with the reason.

Claude Code and Codex also have tools of their own for messages between sessions: `SendMessage` in Claude Code and
`send_message_to_thread` in Codex. Witty doesn't show, count or stop what is sent with those.

**When a Claude Code session isn't told.** If a turn that a message started ends with an error, such as a lost sign-in,
the session isn't told about new messages. After about 10 seconds the Messages page lists it with "It isn't waiting for
messages". What was sent to it stays at **Waiting** until you write to it and a turn ends normally, or until it starts
again. The same goes for an open session after you turned messages off and on again.

**When a Codex session isn't told.** Witty finds the conversation by the name in the terminal title. A new conversation has
no name until your first prompt, and a name can be too long for the title or shared with another conversation. The
Messages page then says "Witty can't tell which session this is", and what was sent stays at **Waiting**. If it doesn't
pass after your first prompt, give the conversation a short name of its own with `/rename`.

**Claude Code's background sessions can't use messages.** The left arrow at an empty prompt moves the session to the
background, and it stays there when you open it again. To get its messages back, press the left arrow, stop the session
with **Ctrl+X**, leave Claude Code, and run `claude --resume` in the same terminal. A `claude -p` that an agent runs
can't read or answer that agent's messages either.

**A restart or an upgrade of the Witty server** keeps the messages. A question that was open closes, its message is not
sent, and the agent is told to send it again.

**When Witty can't read its saved messages**, because of a damaged file or a failing disk, it goes on without them, tells
you, and asks you before any two agents go on. The old file is kept beside the new one, `agent-messages.json` in Witty's
state folder, with `.corrupt-` or `.unread-` and a number after its name.

### Turning messages on and off

Click **Claude Code: Off** or **Codex: Off** at the bottom of the Messages page. Witty also offers it by itself, once
for each kind, when two of these agents are open. A dialog shows the exact command Witty runs and the exact text it adds
to a settings file. Nothing changes until you choose **Add**. The button says **Turning on…** while Witty works, and
**On** a few seconds later. If the settings file exists, a backup is saved next to it first.

| | Claude Code | Codex |
|---|---|---|
| Command | `claude mcp add --scope user witty …` | `codex mcp add witty …` |
| Settings | A hook that waits for messages, on `SessionStart` and `Stop`, and permission for the four tools `list_agents`, `send_message`, `reply_to_message` and `read_messages`, in `~/.claude/settings.json` | None |

**Sessions that are already open.** A Claude Code session that was open before has to start again to get the tools.
Codex sessions get them at once if Codex's shared server is running, and have to start again if not. The Messages page
lists each one that has to, and **Show how** shows the command, such as `claude --resume=<id>`, which keeps the
conversation, or `claude` alone if nothing was said in it yet:

- **Exit this agent, then run this in the same tab:** for an agent that you typed in a shell.
- **Close this agent, then run this in another tab:** for one from a profile, whose tab closes with it.

**The other answers.** **Not now** stops the offers until the Witty server restarts, and **Never** stops them for good.
The buttons on the Messages page still work after both. These answers have nothing to do with the ones about activity
updates.

**Turning them off** stops all messages of that kind of agent at once. Then Witty removes what it added, while the
button says **Turning off…**, and leaves your own hooks, permissions and MCP servers as they are. A permission you
already had for one of the tools stays. If something can't be removed, a notice says what is left.

**When it doesn't work, or Witty asks again:**

- If a step fails, Witty undoes the ones before it and says what failed. An older entry of Witty's own is replaced; your
  own MCP server named `witty` never is: rename it first. Witty also stops, and changes nothing, if the agent's command
  gives an answer it doesn't know, if the entry is in another scope than *user*, or if it is switched off in Codex.
- If Witty stops in the middle, the next start keeps messages off, removes what was added as far as it can, and tells
  you once. An upgrade of Witty can't begin while an agent is being set up; try it again in a moment.
- Witty asks again if what it set up no longer matches: after it was moved to another folder, for example, or if you
  removed its hook or permissions from `~/.claude/settings.json`. The dialog then says that messages were on, and
  also why you are asked if Witty still knows it. Messages are off until you answer. After **Never** it doesn't ask.
  After **Not now**, messages stay off but Witty's entry stays in the agent's configuration.
- If Witty can't read its saved messages when it starts, a notice says so. It may have forgotten what you stopped or
  turned off, so it asks you before any two agents go on.

### Before you turn them on

An agent may do what another one asks. An agent that may run commands without asking you can then be led to by one that
may not, or by a text that one has read.

- **Give each agent only the permissions you would give all of them.** In a mode that skips permission prompts, only the
  model's judgement stands between a message and an action.
- **Be careful with "do what the other agent asks".** You have then passed your say on to that agent. Where Codex lets a
  reviewer model approve actions, it can approve a risky step because of what you said.
- **A Claude Code hook of your own for `Elicitation`** can answer Witty's question about going on in your place.

### After removing Witty

Witty's hook does nothing without Witty, but the agents still try to start its MCP server. Turn messages off before you
remove Witty, or run these afterwards:

```sh
claude mcp remove --scope user witty
codex mcp remove witty
```

For Claude Code also delete the hook entries whose command contains `--wait` and the four `mcp__witty__` rules from
`~/.claude/settings.json`.

Codex shows Witty's tools in every terminal, also outside Witty. There a call fails and says that Witty sees no terminal
that runs the session.

Your answers are kept in `~/.local/state/witty/agent-messaging-consent.json` (or under `$XDG_STATE_HOME/witty`).

## Codex

When Codex handles the mouse, **click** one of its file links for the native preview.
**Ctrl+click** a path Witty recognizes to use [Witty's preview or your editor](links.md#preview-text).
Codex activity starts closed even if you enabled the shared default. Opening it leaves at least
100 terminal columns for the [Codex CLI split view](https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/app/side_pane.rs#L150-L166).

After a restart, Witty can offer `/usr/bin/env TERM_PROGRAM=witty+kitty codex resume <id>` for the conversation in each terminal. Review the command
and choose **Run** to continue. Several tabs can use the same project.

Witty recognizes a profile with `agent = "codex"`, a local interactive Codex process, a hook that the
terminal's own Codex ran or a Codex status report. The official Node launcher works too. For an alias or wrapper, Witty needs to
identify Codex by its executable or a foreground child. To read session files, Witty needs a local CLI
using the server's `$CODEX_HOME` (normally `~/.codex`). Remote sessions, `codex exec` and
`codex app-server` don't qualify.

Witty looks for the full conversation name and project in the terminal title. When the name matches one
thread in `$CODEX_HOME/session_index.jsonl`, Witty uses it for the tab title. A custom Witty tab name
doesn't affect the match. With `codex --no-daemon`, a session start hook can also identify the thread,
if you run the native `codex` directly in the terminal. Started through the npm launcher or inside tmux, the title
decides. Codex's shared server runs the hooks of all terminals, so there the title decides too. If Witty can't
identify it, for example because the name is shortened or shared, Witty falls back to the original command. If it
offers plain `codex`, choose **Don't Run** and type `codex resume` to pick a conversation in that folder.

The [activity panel](#the-activity-panel) follows that thread's history under `$CODEX_HOME/sessions`.
Completed commands appear when Codex saves command execution records in paginated history. Older history
can omit them. Witty estimates the start of an interrupted command from its elapsed time.

To set up hooks, type `codex` in a shell or start a Codex profile. Once Witty detects the local CLI,
choose **Add** to back up an existing `$CODEX_HOME/hooks.json` and add Witty's hooks alongside yours.
If the file changes while the dialog is open, Witty leaves it alone and asks again on a later launch.
**Not now** defers the question until the server restarts. **Never** declines future prompts.

In Codex, open `/hooks`, review the `witty-server` commands with `hook codex` and approve them only if
you trust them. Once Witty verifies the thread's local history, the panel shows running commands
reported by approved hooks, including any that started during verification. Codex 0.179.0 leaves
the exit status out of its completion hook. Witty reads pass and fail results from local history.
With hooks alone, Witty can attribute an interruption only when one command is running in that turn.

Profile launches keep your arguments unchanged and can use approved global hooks. Adding hooks
on the command line could replace your own overrides or run the same hook twice.

## Antigravity

Start the local CLI with `agy` or choose **Antigravity here**. For a custom profile, use
`agent = "antigravity"`. The CLI sends the conversation title with its OSC 7501 status reports,
including over SSH. Brief reports omit the title. Renaming a tab never changes which conversation resumes.

After a restart, review the proposed `agy --conversation <id>` command and choose **Run** to continue.
Witty identifies a local conversation by the single presence lock the CLI holds open. On systems without
open-file sampling, the session-start hook can supply the ID. If Witty sees several locks or conflicting
IDs, Witty falls back to your original command. Check any conversation ID in that command before choosing **Run**.

**Command activity requires hooks.** Witty shows shell commands from the main conversation and their
reported results. It doesn't read Antigravity's conversation database. Status and titles work without hooks.

When Witty detects the local CLI, choose **Add** to install the hooks in `~/.gemini/config/hooks.json`.
Review the path and proposed handlers in the dialog. Witty backs up an existing file and keeps your handlers.
If you edit the file while the dialog is open, Witty leaves your edit in place. Start a new conversation
after setup. The handlers run the hook client only inside Witty.

Antigravity CLI 1.6.1 has no documented session-only hook option. Its
[`--settings` override](https://antigravity.google/docs/settings/) covers settings.json, which
[doesn't load hooks](https://antigravity.google/docs/hooks/). Starting a profile makes no hook file changes.
Choose **Not now** to skip setup for this server run or **Never** to stop the offers.

## Claude Code

Witty detects Claude Code in a terminal four ways:

- **Started from a profile** with `agent = "claude-code"`, such as the built-in `Claude Code here`.
- **Typed by hand:** a Claude Code process in the foreground, however it was installed or started. Witty looks at
  every process of the foreground program, not only the first: `npx` or `bunx`, a launcher script, a renamed link
  (`cc`), and the npm package's wrapper all count. It knows Claude Code by its name or executable
  (`.../claude/versions/...`, `node_modules/@anthropic-ai/claude-code...`), or by the session file Claude Code writes
  for itself, `sessions/<pid>.json` in its config folder (that process's own `CLAUDE_CONFIG_DIR`, else Witty's),
  whose process id and start time must match the process. Witty reads only inside its own Claude Code folder
  (`$CLAUDE_CONFIG_DIR` as the Witty server saw it, else `~/.claude`), so a process pointed at another folder is known
  by its name or executable only. A program it does not know is looked at again over its first few seconds, and
  whenever it starts another program in its place.
- **By its hooks:** a hook event from the terminal (see below), when no process could be named.
- **By its status reports alone**, for example `claude` running over `ssh`. Such a terminal gets a status and a title,
  but no activity panel, since Witty cannot read its files. If Witty then finds the process, it switches to the full
  detection.

Claude Code inside tmux, zellij or screen running in a Witty terminal is not detected by process: it runs under that
multiplexer's own terminal, not in Witty's. Its status reports still reach Witty if the multiplexer passes them
through.

The activity panel reads Claude Code's session transcript, under `~/.claude/projects/` (or under `$CLAUDE_CONFIG_DIR`),
and never writes to it. It works with no setup.

**Hooks make the panel instant.** With Claude Code's hooks, the panel updates as soon as a command starts or ends.

- **Claude Code started from a profile** gets the hooks for that process only, on its command line (`--settings`).
  Witty writes no file. They are the same hooks the dialog below adds, so with both, each hook still runs once.
- **Claude Code typed by hand** can only get them from your own Claude Code settings. The first time Witty sees it, a
  dialog asks: "Turn on instant activity updates for Claude Code?" It shows the exact file
  (`~/.claude/settings.json`) and the exact text it would add.
  - **Add** writes the hooks. A backup of the current file is saved next to it first, as
    `settings.json.witty-backup-<time>`; Witty keeps the newest three backups and deletes older ones. Your own hooks
    are kept. A symlinked settings file stays a symlink. If Add fails (the file is not valid JSON, is read-only or
    belongs to another user, or changed while Witty was writing it), Witty says why, leaves the file as it was, and
    asks again the next time it sees Claude Code; in the rare case that it cannot put the original back, it says so,
    and the backup is beside the file.
  - **Not now** asks again after the Witty server restarts.
  - **Never** never asks again. If Witty cannot save that answer, it says so, and may ask again after the server
    restarts.
  - Closing the dialog or pressing Esc counts as Not now. Nothing is written without Add.
  - If the window is lost with the dialog open (a crash or a lost connection), the next window that shows that
    terminal asks again.
  - The dialog ignores keys and clicks for half a second after it appears, and until any key or button you were
    already holding is let go (at most 2 seconds), so a key you were typing for the terminal cannot answer it. Its
    buttons look disabled until then.

The hooks Witty adds do nothing outside Witty: each one runs only when the terminal was started by Witty and the
Witty server program still exists. So `claude` in another terminal, or after you uninstall Witty, is unaffected.

### Removing the hooks

Open `~/.claude/settings.json` (or `$CLAUDE_CONFIG_DIR/settings.json`) and delete the hook entries whose command
contains `witty-server hook`, or put back the backup Witty saved beside it. The activity panel keeps working from the transcript.

Witty notices that its hooks are gone and asks again, at most once each time the server starts. Choose **Never** to
stop that. Your answers are kept in `~/.local/state/witty/agent-consent.json` (or under `$XDG_STATE_HOME/witty`);
delete that file to be asked again.
