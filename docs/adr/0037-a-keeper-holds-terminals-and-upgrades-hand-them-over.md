# 0037. A keeper holds the terminals, and an upgrade hands them to the new server

- Status: Accepted (2026-12-10); superseded in part by 0050 (the keeper as built) and 0055 (the upgrade as built); revised 2026-12-13 (#515); revised 2026-12-14 (#576); revised 2026-12-15 (#429, #439, #661, #669, #674)
- Date: 2026-12-10
- Deciders: owner, Claude session

## Context
Spec §5.3 and ADR-0001 chose not to hand live PTYs to a new server, and ADR-0034 made a restart cheap by restoring the
layouts with fresh shells. A restart still ends every running program: an agent mid-turn, a build, an editor with
unsaved work. Jetty is developed in Jetty, with new builds installed many times a day, so every install either waits or
ends the work in flight; a server crash ends it too.

Three facts bound what can survive a server:
- A program lives while some process holds its PTY master open. Only its parent can read its exit code; on Linux an
  orphan goes to its nearest subreaper ancestor, else to init.
- The wire changes almost daily (ADR-0012, ADR-0029): a build cannot be expected to speak an older build's client
  protocol, and v1 builds no compatibility machinery for it.
- jetty-vt's terminal state is large and grows with the engine; a data snapshot of it would need a migration for every
  change.

## Decision

### The keeper
- **A new per-user process, `jetty-keeper`, is the parent of every server and a subreaper**
  (`PR_SET_CHILD_SUBREAPER`). `jetty-server`'s background start asks the keeper to start the server (starting the
  keeper first if none runs) instead of putting itself in the background.
- **It holds a copy of every terminal's PTY master.** When a server starts a terminal it sends the keeper, over
  `SCM_RIGHTS`, a copy of the master fd and a pidfd for the child, with the terminal's id and the owning server. The
  keeper never reads or writes a PTY.
- **It reaps orphans and reports their exits.** A program whose server has exited is the keeper's child: the keeper
  reaps it and reports the terminal's exit code to the current server, which handles it as it handles its own child's
  exit. An orphan that exits while no running server owns it (before the next server takes it over) has its exit kept,
  the last 64, for the next server: it is told them with the orphans it takes, and records each terminal as ended
  instead of offering its command again.
- **Ending a terminal closes the keeper's copy.** A copy still open keeps the program from its hangup, so the server
  tells the keeper to close it as part of ending a terminal, beside the signal it sends now.
- **A server that dies is replaced at once.** If the server crashes (a panic, `SIGKILL`, any exit code but 0 and 4)
  while the keeper holds terminals or exits kept for the next server, the keeper starts a new server straight away,
  because a program writing to a PTY nobody reads blocks once the buffer fills. That server recovers the terminals at
  the processes-only step below, arranged by the layout last saved (ADR-0034). A server that exits with code 0 stopped:
  it is not restarted, and the terminals it still owns are let go. If it stopped during an upgrade whose new server had
  been given its terminals, they are let go once that upgrade fails. So is each terminal the old server closed while the
  new one had it, whether the old server still runs or not. A server that exits with code 4 handed itself over
  in an upgrade (ADR-0055). It normally owns nothing by then; if the upgrade failed after that, it was given its
  terminals back, and they are kept and a server started for them, as after a crash.
- **It exits when it holds no terminal, keeps no exit and runs no server.**
- **It is frozen and tiny.** Its socket protocol (start a server, register, hand over and close a terminal, report an
  exit, list the terminals held and their servers) carries a version and changes only by new messages, as the handshake
  does (ADR-0029). It holds no model, no screen state and no configuration, so it is rarely upgraded; when it is, it
  re-execs in place and passes its table to itself in an inherited fd.

### The handoff
"Upgrade…" replaces "Restart Now…" on the older-server banner (ADR-0015, ADR-0029). Pressing it:
1. **Start.** The new client asks the keeper to start the new build's server in takeover mode. The new server connects
   to the old server's handoff socket.
2. **Pause.** The old server stops taking input and reading PTYs, and finishes parsing what it has already read. Its
   windows show "Upgrading…" and block input; their open dialogs are cancelled (the new server asks again where it
   needs an answer).
3. **State.** The old server sends its saved layout, in ADR-0034's versioned layout format with its migrations, and
   each terminal's screen as **VT bytes**: jetty-vt writes the sequences that recreate its scrollback, both screens,
   modes, cursor, scroll region, tab stops, character sets, hyperlinks, title and shell-integration marks, followed raw
   by the bytes of any sequence it had not finished.
4. **Take over.** The new server takes the PTY fds and pidfds from the keeper, and the listening sockets and the server
   and state locks from the old server (a passed fd keeps its `flock`). It parses each screen into a fresh terminal and
   restores the layout with these terminals in place of fresh shells, each holding only a command still held for it
   (offered and not yet run or dismissed), as the takeover after a crash does; never a resume, running or launch
   command, which would run again a program that still runs.
5. **Commit.** The new server says it is ready. The old server sends each of its windows "relaunch", in their own
   protocol, with the new client's path, the window's workspace, active tab and focused terminal, and the clipboard text
   the window owns; then it releases everything and exits. Only then does the new server start reading. Each window
   replaces itself with the new binary, which reattaches and takes the clipboard back.
6. **Abort.** On any failure before the commit, the new server exits; the old server resumes and its windows drop the
   overlay. Nothing is lost.

### Fallback steps
The handoff degrades instead of failing. The new server takes the processes from the keeper whenever it can; what comes
with them shrinks:
1. **Full:** the layout and the screens.
2. **No layout** (the old layout unreadable, as after a downgrade to an older format): the terminals with their
   screens, as the tabs of a new workspace, "Recovered".
3. **Processes only** (the screens unreadable, or the old server gone after a crash): blank screens at default modes,
   and a resize so full-screen programs redraw; enough to finish or quit each program.
4. **Nothing** (the new server cannot take the fds): the handoff aborts and the old server keeps running. The new
   window says so and offers to end the old build's terminals, listing them.

### Nothing runs unseen
- Two servers run side by side only during an upgrade, after which every terminal is the surviving server's.
- An old window still open after step 4 shows a banner that its terminals could not move to the new build and that
  closing it ends them. Its close actions (window, tab, End Workspace, quit) confirm with the list of what ends, and New
  Window and Detach are off.

### Scope
- Linux. Windows keeps restart and restore: ConPTY offers no way to hand a pseudoconsole to another process. macOS has
  no subreaper; its design is decided when the macOS port lands.
- Builds from before the keeper are not supported: moving to the first build with it is a plain restart.

## Alternatives considered
- **Restart and restore only (ADR-0034).** Ends every running program on every upgrade and crash.
- **Re-exec in place.** The same pid keeps its children, but after `exec` there is no way back: a panic in the new
  build's restore ends every program. It also needs a snapshot of the terminal state and model that each build reads
  from the one before.
- **A data snapshot of the terminal state.** A format to migrate on every engine change. VT is a format every build
  already parses, and a round trip (write the bytes, parse them into a fresh terminal, compare) catches state that was
  not written.
- **A separate server per build, whose windows never mix,** with the tray reading each server's status file. Old
  terminals stay in old windows without new features, two servers contend for the state files, and the tray needs a
  cross-version reader.
- **One window holding tabs from several servers, old tabs in a compatibility mode.** The client must speak every
  running build's protocol, and a workspace spans two models.
- **A simplified compatibility mode in the client when a handoff fails.** Brings back a multi-server client; the
  fallback steps give every terminal the new build's features instead.
- **Taking the fds with ptrace (reptyr `-T`).** Both servers cooperate, so `SCM_RIGHTS` is enough; Yama's
  `ptrace_scope` 1, a common default, forbids tracing a process that is not a descendant, and injecting syscalls into a
  multi-threaded server is fragile.
- **A holder process per terminal** (iTerm2, dtach, shpool). One process per terminal and a hop on the PTY path; the
  keeper holds copies and is never on the path.
- **Orphaning the terminals of a failed handoff.** Programs nobody can see or end.

## Consequences
- Upgrades and crashes keep running programs, and their screens come across whenever the handoff works. Crash recovery
  and an upgrade are one path carrying different amounts of state.
- New cross-version contracts, each small: the keeper's protocol (frozen), the handoff messages (a version, the layout,
  the screens, commit and abort), the layout format (already versioned) and VT. The client protocol stays one version
  per build.
- jetty-vt writes all of its state as VT; new state needs its sequence, and the round-trip test holds it.
- jetty-pty takes over PTYs it did not create; a terminal taken over gets its exit code from the keeper.
- A program hangs up only when both the server and the keeper close their copies, so every way of ending a terminal
  goes through the keeper.
- Window positions are not kept across the relaunch (spec §7 keeps none).
- On acceptance this amends spec §5.3, ADR-0001 ("a server upgrade doesn't hand over live PTYs"), ADR-0015 (its stop
  becomes the last fallback), ADR-0029's "Restart now or later" and ADR-0034's "processes cannot survive the server".
- The work: #371 (jetty-vt writes its state as VT), #372 (the keeper and crash recovery), #373
  (the handoff, its fallback steps and the old windows).

## Revisions
- 2026-12-13 (#515). Decision, "Nothing runs unseen", first bullet, replaced: "The new build's Overview lists the
  terminals the keeper holds for an older server, as "Held by an older build" with each program's command line, and can
  end them." Why: the section could not show in normal use (owner ruling on #515).
- 2026-12-14 (#576). Decision, "The handoff", step 4 ("Take over."), replaced: "It parses each screen into a fresh
  terminal and restores the layout with these terminals in place of fresh shells, holding no commands." Why: a command
  still held for a terminal (offered, not yet run or dismissed) was lost on every takeover, after a crash and after an
  upgrade (#576).
- 2026-12-15 (#429). Decision, "The keeper", "A server that dies is replaced at once", replaced: "If the server exits
  while the keeper holds terminals (a panic, `SIGKILL`), the keeper starts a new server straight away, because a
  program writing to a PTY nobody reads blocks once the buffer fills." Why: a server that exited cleanly after losing
  its keeper link was restarted for terminals nobody wanted; the exception covers an old server, which exits 0 once it
  has handed over, before a failed upgrade gives its terminals back (#429, #512).
- 2026-12-15 (#439). Decision, "The keeper", "It reaps orphans and reports their exits", replaced: "A program whose
  server has exited is the keeper's child: the keeper reaps it and reports the terminal's exit code to the current
  server, which handles it as it handles its own child's exit." And "It exits when it holds no terminal and runs no
  server." And in "A server that dies is replaced at once", the clause "or exits kept for the next server" added.
  Why: an orphan that exited before any server took it over was dropped, and the next server offered its command again
  (#439).
- 2026-12-15 (#661). Decision, "The keeper", "A server that dies is replaced at once", replaced: "If the server crashes
  (any exit but code 0: a panic, `SIGKILL`)" and "A server that exits with code 0 (it stopped, or handed itself over in
  an upgrade) meant to exit: it is not restarted, and the terminals it still owns are let go. The exception is a server
  that a failed upgrade gave terminals back to: it exits 0 after handing them off, so its exit counts as a crash." Why:
  code 0 said two things, so the keeper had to remember which server a failed upgrade had given terminals back to, and
  one that served on and later stopped cleanly was restarted for terminals nobody wanted.
- 2026-12-15 (#669). Decision, "The keeper", "A server that dies is replaced at once", added: the sentence on a server
  that stopped during an upgrade. Nothing replaced. Why: its terminals stayed with the new server, whose failure then
  read as a crash with terminals left, so a stop during an upgrade could start a server for the programs just ended.
- 2026-12-15 (#674). Decision, "The keeper", "A server that dies is replaced at once", added: the sentence on a terminal
  the old server closed. Nothing replaced. Why: the keeper ignored that close, since the new server owned the terminal,
  and a failed upgrade then gave back a terminal its server never closes again: an ended program's entry that a later
  crash restarted a server for, or a refused orphan's program running unseen.
