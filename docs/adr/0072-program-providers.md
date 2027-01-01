# 0072. Program providers name the host or database a terminal is on

- Status: Accepted; revised 2027-01-01 (#852)
- Date: 2026-12-31
- Deciders: owner, Claude session
- Related: ADR-0004 (no rule language), ADR-0019 (statuses, the foreground poll), ADR-0028 (git context), ADR-0060 (what
  the router may wait for)

## Context
A tab with `ssh` or a database client in front was named after the local folder, or after whatever title the far side
set. The Overview listed it under the local worktree. It also showed Working for the whole session, because any program
in front for 10 seconds counts (#806). The product design (§11) asks for the host or database in the tab, with nothing
installed on the remote host.

Only the program's command line says where it went, and a database client's can hold a password.

## Decision
- **Programs get a port of their own, `ProgramProvider`, beside `ContextProvider`.** A provider is pure: it gets the
  front program's name, its arguments and whether its input is the terminal. It answers with a `Place` (an ssh host, or
  a database with its client) and whether the program is at an interactive prompt. `ContextProvider` answers for a
  folder and brings a thread, caching, file watching and retries, which a running program doesn't need. `SshProvider`
  (`ssh`, `mosh`) and `DatabaseProvider` (`psql`, `pgcli`, `mysql`, `mariadb`, `sqlcmd`, `sqlite3`) live in
  `witty-core`, and `apps/server` registers them. Each passes the shared suite `program_provider_conformance`.
- **A provider lists the names it answers for, and arguments are read only for those.** `/proc/<pid>/cmdline` is in the
  process's own memory, so the read can wait for that process's memory lock, and the router waits with it. Under a
  stress test, a process of 6 GB that forked again and again, the longest such read took 262 ms. Reading the name took
  2.4 ms at most.
- **The router looks when the foreground changes, for 1 second, and then stops.** A shell starts a program in two steps,
  so the first look can find the shell's name. A launched command gets 30 seconds, because the login shell reads its
  startup files first. A title that arrives while the front program isn't recognised yet makes the router look too, so
  that a quick login's title counts as the far side's. A recognised program isn't read again while it is in front.
- **The place is where the command first connected.** A second `ssh` on the host, `\c` in `psql` or `use` in `mysql`
  doesn't change it. It goes when the program leaves the front, and a title set from there goes with it.
- **The place comes first in the name, as typed,** without a user name or port. For ssh, the title from the far side
  follows, without the host it starts with. A database terminal is always the label and the client
  (`staging@db-1 · psql`); the client's own title isn't added. A name the user gave the tab stays as it is.
- **The place is never saved,** neither in the layouts nor in an upgrade's handoff. The next server finds it again from
  the running program.
- **A prompt counts as work only while it prints steadily:** Working after `long_running_secs` of output with no pause
  over `busy_min_secs`, until the user types or `quiet_after_secs` of silence. Its end gives no Done or Failed, because
  `ssh` passes on the exit code of the last remote command. The exception is ssh's own error, code 255, after
  `long_running_secs`. One-shot commands, tunnels and input that isn't the terminal keep the rule for programs.
- **Command marks at a prompt can be those of a shell on the far side.** So a command's start counts there only with
  Witty's nonce, and a mark ends the place only once another process is in front.
- **A database is named only when the whole command line has an allowed form.** A name has letters, digits and
  `_ - . $ +`, and doesn't start with a dash. Paths, URLs and connection texts must be well formed as a whole. Anything
  else, such as an unknown option or a word too many, names nothing. A list of refused characters kept missing ways in
  which a mistyped line shows a part of a password. A property test (`program/database/tests/mistakes.rs`) makes such
  mistakes in every form and names the ones that still show something.
- **A client that names nothing clear is shown as the client alone** (`mysql`). Its title can't hold a password, which
  the shell's can. Nothing says that it works elsewhere, so windows get no place for it, and the folder, the branch and
  the Overview's group stay.
- **With a database client in front, a title with its name as a word isn't kept.** It is most likely the shell's, with
  the command line in it. It would be saved for Recently Closed and shown again when the client ends. Any other title
  of the shell stays, so that one the user set survives. An ssh command line holds no password and stays too.
- **Arguments are never logged, and `ForegroundCommand`'s `Debug` prints only how many there are.**

## Alternatives considered
- **Extending `ContextProvider`.** It answers for a folder; see above.
- **Letting the remote shell report its host.** It would also follow a second `ssh`, but works only where the remote
  shell is set up for it. That is #71.
- **Never showing Working at a remote prompt.** Simpler, but a long remote build would look idle.
- **Rules in the settings file** (process `psql`, label from `-d`). Dropped with plugins (ADR-0004).
- **Refusing known bad characters in a name.** Tried, and it missed cases twice.
- **Reading every program's arguments.** One large program that starts others would hold every terminal. So `pgcli`
  isn't looked for among all `python` programs.
- **Looking for `ssh` in a script or later in a pipeline.** It needs scans of all processes for a rare case (#712).
- **Looking for longer than 1 second, or checking the name on every poll.** It would find a user's wrapper that works
  longer before `exec ssh`, at the cost of reads for every program.
- **Reading the environment or the configuration files** for a database they choose. The environment can hold a password
  (`PGPASSWORD`), and the files would be read on the router's thread, a set of rules per client.
- **Showing the address `ssh` resolves a host to.** The user knows the name they typed.

Smaller choices that may come up again:
- The tooltip's `Connected to` replaces the local folder, worktree and branch, which say nothing about the far side.
- A command that names only a database host is named after that host.
- `sqlite3` shows the file's name without its folder. A database in memory has no name, so the tab says `sqlite3`.
- The Overview still offers to move the terminal to its repository's workspace: workspaces go by the local folder.
- A scratch terminal keeps the title "scratch". Search finds it by its host or database.
- `ssh -o` values that change whether there is a prompt (`RequestTTY`, `SessionType`) aren't read, as the same settings
  in ssh's configuration aren't.

## Consequences
- **Naming another program is a new `impl ProgramProvider`** and its registration in `apps/server`. Answer for few
  names, of small programs: a provider runs on the router's thread, and reading a stuck program's arguments can hold
  every terminal, with no limit.
- **Parts of a password can still show, where the line has the form of a correct one:**
  - a word alone after `-p`, `-W` or `--password`. In `mysql -p secret` the client takes `secret` for the database, and
    `mysql -p staging` must work;
  - a word alone after another option that takes none or has its value already, or after a command (`psql -w SECRET`,
    `psql -v NAME SECRET`, `sqlite3 .key SECRET`), and one glued to `-w` (`psql -wdSECRET`);
  - a word after `mysql -password`, once the client has overwritten its arguments;
  - the rest of a password with a space and no quotes (`mysql -h db-1 -p12 SECRET`);
  - a password with nothing between it and a name, or without its option's dash (`mysql pSECRET`);
  - a URL that the client too reads as plain hosts and a database (`postgres://u:5432/word`, and the rest of a password
    after a comma that isn't escaped, `postgres://u:12,SECRET/staging`).

  They stay because refusing them would take the name from correct command lines. The user guide says so.
- **A shell that puts the command line in its title** shows what was typed until the next look at the front program,
  at most half a second when the server isn't busy. A title with only an alias for the client (`db -pSECRET`) isn't
  dropped: it is hidden while the client runs, but is saved and can show again until the shell sets another.
- **A line that goes on after the client** (`mysql staging; make`) is no longer in the title then.
- **With shell integration, Witty saves the whole line of a running command for Re-run,** passwords included. That is
  older than this decision (#853).
- **Unusual names are lost:** server databases with a space, paths with `=`, `(` or `@`, URLs with a `=` or `#` in the
  password. Such a tab shows only the client.
- **`pgcli` is recognised only until it has connected,** when it gives its process another name. After Ctrl+Z and `fg`,
  or a new server, it has no name and counts as an ordinary program.
- **Only the leader of the foreground process group is read,** so a client behind `sudo`, in a container or inside
  `tmux` isn't recognised.
- **Steady output that isn't work,** as from `htop` on a host, still shows Working. A query that prints nothing while it
  runs shows nothing.
- **Recently Closed lists a tab by the last title set in it,** without the host or database, since the place isn't
  saved.
- **Checked against the clients' manuals and sources** as of this date, with the versions in each reader's module
  comment. `sqlite3`, `psql`, MariaDB's client and the Go `sqlcmd` were also run in a real terminal and got their
  names. NOT MEASURED: `pgcli`, MySQL's own client, Microsoft's ODBC `sqlcmd`, and any prompt connected to a server.

## Revisions

- 2027-01-01 (#852). Why: without a clear name the tab kept the shell's title, which can be the whole command line with
  a password in it, although Witty knew the client. In Decision, two points were added: the client alone, and the titles
  that aren't kept. The previous text was, in Decision, "A database is named only when the whole command line has an
  allowed form",

  > Anything else, such as an unknown option or a word too many, gives no place.

  in "Smaller choices that may come up again",

  > - `sqlite3` shows the file's name without its folder, and a database in memory has no name.

  and in Consequences,

  > - **A shell that puts the command line in its title** shows what was typed when there is no place, as before, and
  >   Recently Closed can keep that title also for a tab that had one. With shell integration, Witty also saves the whole
  >   line of a running command for Re-run, passwords included. Both are older than this decision.

  > Such a tab is named as any other.
