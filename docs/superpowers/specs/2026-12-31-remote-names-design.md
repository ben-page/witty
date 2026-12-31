# Names for ssh and database terminals — Design

Date: 2026-12-31
Status: Approved 2026-12-31
Issue: #806. Product design: `2026-12-04-agent-terminal-design.md` §11.

## Why

An ssh tab is named after the local folder unless the remote shell sets a title, and the Overview lists it under the
local worktree. It also shows Working for the whole session, because any program in front for 10 seconds counts. The
user can't tell which machine a tab is on, or trust its status.

## Goals

- A tab always says which host or database it is on.
- The Overview groups by it inside a workspace.
- An idle remote or database prompt shows no status.

**Non-goals:** installing anything on the remote host (#71); names for containers; a rule language in the settings
file; knowing where the user goes after connecting.

## What the user sees

```
Tab:       build-box · htop
Overview:  ▾ ops
             build-box
               ● build-box · htop
               ○ build-box
             staging (psql)
               ○ staging · psql
```

### Names

- **The host comes first, always** (owner, 2026-12-31): a long title is cut at the end, so the host stays visible.
- The host is the one typed (`ssh build-box`), not the address ssh resolves it to. The user name and port are left out.
- After it comes the title the remote side set, including a remote agent's session name. With none, the tab shows the
  host alone.
- A title starting with the same host doesn't repeat it: `deploy@build-box: ~/app` shows as `build-box · ~/app`.
- A title from the local shell is ignored: one set before ssh came to the front, or one that starts with the ssh
  command itself. The first title that arrives with ssh in front can be from either side, so it also counts as the
  local shell's when it has `ssh` or `mosh` as a word, as in `~/app - ssh`.
- A name the user gave the tab is shown as it is.
- **Databases:** `staging · psql`, or `staging@db-1 · psql` when the command names a host. Only what the command
  names is shown; when it names nothing, the tab is named as today. A password in a connection URL or an option is
  never kept, shown or logged.
- The name goes when the program ends and the local shell is back.

### Overview and branch label

- In **Group by Workspace**, a terminal on a host or database is listed under that heading instead of its local
  worktree. Headings appear when a workspace's terminals are in more than one place, as they do for worktrees now.
- **Group by Status** keeps its headings. Its rows show the new names, and search finds them.
- The local branch and folder are hidden on such a terminal. They describe this machine, not the remote one.
- Workspaces are unaffected: the terminal's local folder still decides which repo's workspace it belongs to.

### Status

For an **interactive** ssh or database prompt:

- **Working** starts after 10 seconds of steady output (`long_running_secs`), where no pause is longer than 2 seconds.
  It ends when the user types, or as **Gone quiet** after 30 seconds of silence (`quiet_after_secs`).
- The end of the session gives no Done or Failed. ssh passes on the last remote command's exit code, so today leaving
  with `exit` after a failed command can show Failed.
- **Exception:** ssh exit code 255 after 10 seconds or more shows Failed. ssh uses it for its own errors, such as a
  lost connection.

A program's own reports (OSC 7501 and OSC 9;4), bells and notifications work as now.

A one-shot command (`ssh build-box make`, `psql -c …`, or input that isn't the terminal) keeps today's rule. So does a
tunnel (`ssh -N`).

## Approaches

1. **A second small provider trait, for programs (chosen).** A provider is given the front program's name and
   arguments and answers with a place, such as a host. ssh and databases are one implementation each. It needs no
   setup and nothing on the remote host.
2. **Extend `ContextProvider`.** It answers for a folder, with caching, file watching and retries that a running
   program doesn't need.
3. **Let the remote shell report its host.** It would also follow a second ssh, but works only where the remote shell
   is set up for it. That is #71.

For Working, the alternative was never showing it on a remote prompt. That is simpler, but a long remote build would
look idle.

## How it works

- **witty-core:** the provider trait, the place it answers with, both providers (pure argument parsing), the naming
  rule, and a status input that says the front program is an interactive prompt.
- **witty-server:** reads the front program when it changes. A shell starts a program in two steps, so it looks again
  for about a second when the first look may have been early. It also looks when a title arrives, so a quick login's
  title counts as the remote side's. The place is kept beside the git context, never saved.
- **witty-protocol:** the place is a field of `TerminalView`, so the protocol version goes up.
- **witty-ui:** Overview headings, search, and hiding the branch and folder.
- **ssh arguments:** options with a separate value (`-p 22`), options after the host, `ssh://` addresses, and `-t`,
  which makes a command interactive. mosh is included if its running client names the host.
- **Databases first supported:** `psql`, `pgcli`, `mysql`, `mariadb`, `sqlcmd` and `sqlite3`. Check each one's
  arguments against its manual.

Build ssh first, then databases. Each part is useful alone.

## Known limits

- **The name is where the command first connected.** A second ssh inside the session, or `\c` in `psql`, doesn't
  change it. The user guide says so.
- A database chosen by an environment variable or a configuration file isn't shown.
- ssh inside a script or later in a pipeline isn't recognised (#712).
- Steady output from something like `htop` still counts as Working.

## Checks

- Unit tests for argument parsing, including passwords in every form the supported programs accept.
- Status tests: an idle prompt, a steady build, a build with pauses, typing, exit codes 1 and 255, a one-shot command.
- Snapshots of the Overview with a worktree, a host and a database in one workspace.
- An end-to-end test with a stand-in `ssh` program, so no test needs a network or a real host.
- User guide: `agents.md` (statuses, tab title), `workspaces.md` (branch label), `notifications-and-tray.md` (groups).
