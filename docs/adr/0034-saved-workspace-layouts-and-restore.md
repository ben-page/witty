# 0034. Saved workspace layouts, restored detached with fresh shells

- Status: Accepted (2026-12-10); amended by 0037 (running programs survive the server on Linux); superseded in part by 0055 (layout version 4, kept ids and which workspaces a window showed); revised 2026-12-13 (#516); revised 2026-12-14 (#444); revised 2026-12-15 (#647, #658). Revised 2026-12-17 (#678)
- Date: 2026-12-10
- Deciders: owner, Claude session

## Context
Spec §4.5 and §9 choose browser-style restore: remember where each pane was and what it ran, not its process state
(ADR-0007). Until now only Recently closed survived the server: a reboot, a logout or a newer client restarting the
server (ADR-0015) sent `SIGTERM`, which ended every terminal into a flat Recently closed list with no workspaces, tabs or
splits, and a crash or `SIGKILL` wrote nothing at all, so the sessions themselves were lost. Processes cannot survive
the server (spec §5.3), so what can survive is the arrangement: windows' workspaces, their tabs and split trees, and
each terminal's folder and what it ran.

Two risks bound the design. Saved scrollback puts secrets on disk in plain text (kitty and Windows Terminal store it).
Running a saved command again on its own is unsafe: it may be destructive, interactive or tied to a context that is
gone (Zellij holds commands behind "Press ENTER to run"; tmux-resurrect runs only a safe list).

## Decision
- **What is saved.** The server keeps every workspace's layout in `$XDG_STATE_HOME/witty/layouts.json`: its name,
  whether the user named it, its repo, its tabs in order with the active tab, each tab's split tree with ratios, its
  focused terminal and custom title, its scratch terminal, and whether a window showed it. Per terminal: its folder,
  title, profile name, the command it was launched with, the agent detected or launched in it (adapter and session id),
  the trusted command its shell was running (shell integration), and a command still held from an earlier restore. Never
  the screen, scrollback or the launch's environment.
- **The format.** A versioned JSON store file like the others in `witty-persist` (`{"version":1,"workspaces":[…]}`,
  with their shared rules). A split is `{"split": {dir, ratio, a, b}}` and a terminal is `{"leaf": {...}}`. The file is
  private (0600 in a 0700 folder) and written atomically: a private temp file beside it, `fsync`, rename; a failed
  write leaves the previous file whole. A damaged file is moved aside (`layouts.json.corrupt-<time>`) and
  nothing is restored from it; a newer build's file is never changed (next item). On load, a field core or the wire
  would refuse (a command with control characters or over the cap, an invalid agent id, a profile name the wire
  refuses) is dropped and logged, never the terminal; titles are cut to the wire's cap. A format change bumps `version`
  with its migration step, as for every store.
- **After a downgrade** (#658). `layouts.json` is the one name every build reads, and a build writes it unless it holds
  a newer version. While it does, a build of version N keeps its layouts beside it in `layouts.v<N>.json`, and logs that
  once per load. Each save writes a `generation` beside `version`, one past the highest in any of these files, and a
  build restores the file with the highest generation among those it can read. So after an upgrade back, the layouts
  saved last win, **whole**, whatever the clock did. Before the newer build first writes over its own earlier file, it
  renames it to `layouts.superseded.json`: it may hold what the older build never saw. One is kept, the latest, and
  nothing reads it; a person can copy it back. The older build's file goes once the newer build's own is durable. A
  server that loaded no workspaces writes no empty layout until it has had one to save, so a build started and stopped
  unused does not win. `generation` is part of the file's envelope, the same in every version, so it needed no version
  bump, and an upgrade's bytes (ADR-0055) do not carry it. Bound: a build from before this rule restores nothing from a
  newer file and saves nothing while it is there; the newer build then restores `layouts.json` as it left it. An upgrade
  from an older build that nobody used still hands on its empty layout, which wins; the arrangement from before is then
  in `layouts.superseded.json`, unless the new server could not read the older build's file as it started, in which case
  no such copy is made. Cost: a short visit to an older build replaces the arrangement from before it; and a save that
  is interrupted, or that cannot remove a file, can leave a stale one beside `layouts.json`, which then wins over what a
  build from before this rule saves. The exact rules are in `crates/witty-persist/src/versioned/beside.rs`.
- **A layout file that cannot be read at start** (its permissions, a failing disk; #658) is neither removed nor written
  over. The start goes on without it, and leaves it in place, so fixing the cause and restarting before anything is
  saved restores it. The next save first keeps it as `<file name>.unread-<time>`, with a warning: the running server
  never loaded it, and left as it was it could later win over everything saved since. The file that save writes over
  stays in place as well until the write replaces it, so a write that fails loses nothing. One exception: a file of
  another user (one `sudo witty` with the same home folder) can be neither linked nor read, so it is renamed, which
  needs only the folder's permission; otherwise it would block every save. Cost: if that write then fails as well, only
  the `.unread-` name remains, and correcting its permissions no longer restores it. When it cannot be renamed either,
  the save fails; it is never written over.
- **When it is saved.** The router marks the layouts changed on every message it handles and on a folder it observes
  changing. At most once per second after a change, or in the same router turn when a terminal is started or taken over
  or could not be (a reopened terminal whose launched command fails right after starting counts), or a held command
  is run or dismissed, it builds the layouts from the model and, if anything besides terminal titles differs from the
  last save, sends them to the existing `witty-persist` thread, which coalesces to the newest and writes. Saved at once,
  a terminal made just before a crash is taken over in its place, not in "Recovered", a command already answered is not
  offered again, and the session of a terminal that did not come back is not recorded a second time; all are rare next to
  the drags and resizes the delay exists for. Bound: the persist thread writes that save after the turn, so a `SIGKILL`
  before the write still loses it; a panic waits for it (bounded). A program retitling itself many times a second never
  rewrites the file; its title rides along with the next real change. Nothing is saved on a PTY read loop or the render
  path, and the router never touches the disk.
- **Restore.** On start, the server restores whatever the file holds. The file holds workspaces only when the last
  server ended without Quit and End Everything and with workspaces open: a crash, `SIGKILL`, a reboot, a logout or a
  restart for an upgrade. Each workspace comes back **detached**, the most recently used last, so a plain `witty`
  reattaches it first; every terminal starts as the shell in its saved folder (the home folder when none was saved), and
  never in another, with its profile's name and saved title. The Overview lists them like any detached workspace. When
  the folder is missing (a network drive not mounted yet), or neither the shell nor a fallback shell can be started, the
  terminal is left out of its workspace (a workspace with no tab left does not come back) and its session goes to
  Recently closed (#647): its folder, title, profile and agent session, and the command it would have held. An agent's
  resume command is not recorded, since the agent session is, nor a profile's launch command, since the profile starts
  it again. Cost: a login before a drive is mounted loses those terminals' places in the layout, though not their
  sessions (the newest 50). A program a crashed server left running that cannot be taken over (ADR-0037) is closed in
  the keeper, and its terminal's session goes to Recently closed in the same way. One in "Recovered" has no saved
  session (a terminal whose saved tab was skipped, over the cap or split too deep, included): it is recorded as one that
  exited. The first window that attaches after the restore is told once how many terminals could not start or be taken
  over.
- **A reopen that cannot start** puts its record back in Recently closed as it was, in its old place (#647). Its start
  fails when a restored terminal's would, except that a launched command tries no fallback shell, and also when the
  profile's command it launches exits with a failure within `Intervals::quick_exit` (2 s) of starting, the rule that
  tells the window the command failed right after starting: a launched command runs through a login shell, so a missing
  program is known only from that exit. A shell that started is known at once, whatever it does next.
  Its old place is by id, which only grows, so a session closed meanwhile does not move it; at the list's cap the oldest
  goes, be it this one. The record is taken from the list in memory only, and each batch of saves writes Recently closed
  before the layouts, both after the start's outcome: a crash in between can show a session twice, or leave a program
  just started to be taken over into "Recovered", and loses one only where no keeper runs.
- **If a Recently closed save fails** with an I/O error, the writer retries it immediately once before writing
  layouts. If both attempts fail, the writer logs the risk and continues saving layouts. A failed start can
  then lose its session on restart. Holding layouts back indefinitely could discard later work or restore
  terminals the user deliberately ended.
- **Nothing runs on its own.** A terminal that ran something other than a plain shell holds one command: a command
  still held from before; else the agent's resume command from its adapter (the optional `AgentAdapter::resume_command`,
  reached through `AgentService::resume_command`; Claude Code: `claude --resume=<id>`, only for a safe id); else the trusted command its shell was running; else the command it was launched
  with, quoted for a shell. A window showing the terminal, while no program runs in it, asks with the re-run dialog
  ("Run" / "Don't Run" / Cancel) and answers with `ClientMsg::AnswerHeld`. Run types the command at the prompt (in the
  terminal's paste mode); a terminal whose foreground is a program, or whose shell reports a running command, keeps its
  command, the window gets a notice and asks again once the terminal is idle. Cancel leaves the command held and that
  window does not ask again; another window does. A held
  command is saved, so it survives further restarts until answered.
- **Ending.** Quit and End Everything clears the saved layouts at once (the user ended everything on purpose;
  restoring would surprise). Closing a window and detaching keep them. A server that exits because its last terminal
  ended saves an empty layout on its way out. A panic that ends everything saves nothing more: the layouts last saved
  are restored, as after a crash.
- **`SIGTERM` keeps the layouts.** This amends ADR-0015's "`SIGTERM` stays Quit and End Everything": on `SIGTERM`,
  `SIGINT` or `SIGHUP` the server still notes every terminal's folder, ends every terminal, tells every window
  `WindowClosed` and exits, but it saves the layouts instead of clearing them and records **no** Recently closed
  sessions, since the next server restores them. If a terminal ended on its own since the last save, the pending change
  is not saved: when a session shuts down, its shells can die before the server handles its own signal, and the layout
  from before that is the one to restore.

## Alternatives considered
- **Save scrollback** (kitty's `restore_session_after_logout`, Windows Terminal from 1.21). Puts secrets on disk in
  plain text and makes the file large; the owner's browser-style restore rules it out.
- **Run saved commands again automatically,** or a safe list (tmux-resurrect). A command's safety depends on its
  context, which a list cannot know; holding every command behind the re-run dialog costs one click.
- **Restore attached, reopening the windows.** Windows open where the desktop places them (no size or position is
  remembered, spec §7) and several windows at once after a login is a surprise; detached workspaces wait in the
  Overview and the switcher, and a plain `witty` reattaches the most recent one.
- **Save on every change** without the one-second delay. A burst (a split, a resize, a few `cd`s) would `fsync` the
  file for each; one second bounds both the writes and what a crash loses.
- **A periodic save** (Zellij every 60 s). Loses up to a minute on a crash and writes while nothing changes.
- **Restore both files' workspaces after an upgrade back.** After two upgrades that keep the programs, every terminal
  would appear twice, live in "Recovered" and as a fresh shell in its old place, and terminal ids cannot tell: an older
  build that starts cold issues the same ones again.
- **Tell the later file by its modification time.** A clock set back makes the stale file win, and the next save makes
  that permanent.
- **Keep recording Recently closed on `SIGTERM`.** Every restart would push the restored terminals' sessions into
  Recently closed as well, evicting the user's real history (it holds 50) with duplicates of terminals that came back.
- **Quit and End Everything puts whole workspaces into Recently closed** for reopening with their layout. Larger (a
  new kind of Recently closed entry, its menu and Reopen path); the owner chose clearing.
- **Processes that survive the server** (iTerm2-style per-terminal holder processes). Keeps the programs themselves
  running through a crash or an upgrade; large on Unix and not planned.

## Consequences
- A crash or a reboot costs the processes and their screens, not the arrangement; an upgrade restart through
  "Restart Now…" brings the workspaces back once both the old and the new server save layouts.
- `witty-core` holds the saved types and the restore rule (`Model::saved_layout`, `Model::restore`,
  `Model::end_for_restart`, `SavedTerminal::held_command`) and the `LayoutStore` port; `witty-persist` holds the JSON
  format; the server holds the save timing (`LayoutSaver`) and the restore at start. File I/O stays on the persist
  thread.
- The wire carries a terminal's held command (`TerminalView::held_command`) and its answer (`ClientMsg::AnswerHeld`),
  protocol 20. The held-command dialog is one the user did not open, so it arms before it takes an answer, as the
  consent dialog does.
- A held command typed before the shell's line editor starts lands in its cooked-mode line buffer (4095 bytes); the
  window asks only once the terminal is shown, so in practice the prompt is up.
- Every `ServerConfig` names a `LayoutStore`; tests and tools that need none use `NoLayouts`.

## Revisions
- 2026-12-13 (#516). Decision, "What is saved", added whether a window showed the workspace
  so an upgrade could reopen the visible workspaces and leave the rest detached. The list
  previously ended with

  > focused terminal and custom title, and its scratch terminal.
- 2026-12-15 (#658). Decision, "The format", replaced: "An unreadable file" and "and nothing is restored; a file from
  a newer version restores nothing, is warned about once, and is never overwritten." Added after it the items "After a
  downgrade" and "A layout file that cannot be read at start", and to Alternatives considered the items on restoring
  both files and on modification times. Why: an older build refused to save for as long as it ran, so every layout
  change after a downgrade was lost; and with more than one file, a save could remove one the start could not read.
- 2026-12-15 (#647). Decision, added: the item "A reopen that cannot start", and in "When it is saved" the words on a
  launched command. Nothing replaced. Why: the rule was only in the code, and an entry put back was saved up to a
  second before the layouts stopped naming its tab, so a crash between the two brought back both.
- 2026-12-15 (#647). Decision, "Restore", replaced: "every terminal starts as the shell in its saved folder (the
  server's folder if that is gone)," and "When neither the shell nor a fallback shell can be started, the terminal is
  left out". Why: the text named a folder the code never used (it was the home folder), and a command or an agent
  session offered in another folder than its own does the wrong thing there.
- 2026-12-15 (#647). Decision, "When it is saved", replaced: "or in the same router turn when a terminal is started or
  taken over or a held command is run or dismissed, it builds" and "is taken over in its place, not in "Recovered", and
  a command already answered is not offered again; both are rare next to". "Restore", added: the sentences on a terminal
  for which no shell can be started, on one that cannot be taken over, and on the notice of how many. Why: the first
  one's session was lost and the second's kept without its command and agent session; and the layouts named either until
  some later change, so a server that crashed soon after each start would have recorded it again every time.
- 2026-12-14 (#444). Decision, "When it is saved", replaced: "At most once per second after a change it builds the
  layouts from the model and, if anything besides terminal titles differs from the last save, sends them to the
  existing `witty-persist` thread, which coalesces to the newest and writes." Why: a tab made, or a held command
  answered, within a second before a crash was lost from the saved layouts, so its terminal was taken over into
  "Recovered" and an answered command was offered again (#444, #576).
- 2026-12-17 (#678). Added "If a Recently closed save fails" to Decision. A single failed write could lose a
  restored session when the following layout save removed its tab. A retry covers that failure while keeping
  later layout saves independent of an ongoing storage problem.
