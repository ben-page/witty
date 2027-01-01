# 0071. A systemd scope per terminal, and one for the server and its keeper

- Status: Accepted; revised 2027-01-01 (#871)
- Date: 2026-12-31
- Deciders: owner, Claude session
- Related: ADR-0021 (who links D-Bus), ADR-0037 (the keeper), ADR-0060 (the server's threads)

## Context
A desktop runs Witty as one systemd user unit, whose default is `OOMPolicy=stop`. When the kernel killed one program
for memory in any terminal, systemd stopped that unit: every terminal, the server and the keeper ended (#798). The
keeper could not help from inside the same unit.

A memory kill in one terminal must leave the server, the keeper, the other terminals and that terminal's own shell
running. It must not do so at the price of a terminal that opens noticeably later, a slow bus that stops one from
opening, or a program that lives longer or shorter than before.

## Decision
- **Each terminal's program runs in a transient systemd scope of its own**, `witty-terminal-<id>-<nonce>.scope`. The
  server asks the user's systemd for it over D-Bus. Memory use then also shows per terminal.
- **The keeper and the servers it starts share one scope**, `witty-server-<nonce>.scope`. The process that starts the
  keeper places it, or places the server when it starts without a keeper; servers inherit the keeper's. Without it, a
  memory kill of a window or of a Git process in the first window's unit would still end every terminal. A server run
  by hand with `--foreground` stays where it is.
- **A window that the tray opens runs in a scope of its own too**, `witty-window-<nonce>.scope`, which the tray asks
  for. The server starts the tray, so the window and what it opens, such as a browser, would otherwise run in the
  server's scope. A window started by the desktop or by another window runs where its starter does.
- **A program runs only once it is placed, or its placement has failed.** The forked child reports its pid and waits
  before `exec`. It is let go once `/proc/<pid>/cgroup` names the scope. systemd's reply is not enough: in 14 of 15
  trials it came before the move.
- **Placing is bounded, and a failure never fails a start.** It has 500 ms. After that, or on any error, the program
  starts where its starter runs, as before. The child also lets itself go after 1 s, and a cancelled start ends it.
- **After a bus that cannot be reached, or any placement that ran out of time, none is tried for 30 s,** so a restore
  of many terminals pays the wait once. That includes a placement systemd accepted but did not carry out in time. A
  refusal starts no pause.
- **The scope's properties:** `CollectMode=inactive-or-failed`, `TimeoutStopUSec` 10 s (as desktop app units have),
  `OOMPolicy=continue`, and `PartOf`. systemd before 253 has no `OOMPolicy` for scopes and does not stop them on a
  memory kill, so a refused request is made once more without it.
- **A scope is `PartOf` every unit in the `PartOf` and the `BindsTo` of the unit the asking process runs in,** so the
  end of the session, which stops that unit, stops the scopes too. Desktops make their apps `PartOf` the session. A
  compositor that runs as a user service can be tied to it by `BindsTo` alone, and what it starts can run in its unit.
  The scope has no `BindsTo` of its own, which would start the other unit. The scopes of terminals and of the tray's
  windows copy the list from the server's.
- **When both lists are empty, a program that a compositor or a launcher started is tied to the session by its unit's
  name.** niri puts each program in a scope of its own that has neither list. From a scope named `app-….scope`
  (systemd's convention for desktops) or `niri-spawn-….scope` (niri after 26.04), the new scope is `PartOf`
  `graphical-session.target`, if that is active. From any other unit it is part of nothing, as the same user can be at
  the desktop, logged in over ssh and running services that linger, all at once: a `session-N.scope`, which asks for
  no scope anyway, a scope made by hand with `systemd-run`, one that tmux made for a pane, and every service.
- **A program is not placed when one of these answers cannot be read.** Its scope could outlive logout. The cost: no
  protection where systemd refuses that read.
- **Witty never stops a scope.** Closing, quitting, a crash and an upgrade signal the same processes as before, and a
  program that left its terminal's session lives on as before. A scope goes when its last process does. One change:
  stopping the unit of the window that came first no longer ends the server.
- **Scopes are used only where all of these hold;** elsewhere programs start as before:
  - Linux, with the asking process in cgroup v2 below `user@<uid>.service`. In a login session's own scope
    (`session-N.scope`) programs can outlive the user manager, and moving them would end them with it.
  - The bus is `$XDG_RUNTIME_DIR/bus`, never `DBUS_SESSION_BUS_ADDRESS`, which can name a private or an ended bus. So a
    sandboxed build with a runtime folder of its own never reaches the user's systemd.
  - The bus sees the asking process under the pid it has for itself. In a container with its own pids, a pid sent to
    systemd could name an unrelated process.
- **The server program links D-Bus for this one use**, an exception to ADR-0021. Its reason, a bus stall beside
  terminal I/O, does not apply: a thread of its own (`witty-scopes`) owns the connection, and the router waits for it
  no longer than for any start. The `witty-server` crate and the keeper still link none.
- **Boundaries.** `witty-dbus` holds systemd's names and calls. `witty-platform` holds the port (`ProcessScopes`), the
  held spawn (`spawn_placed`) and, behind feature `systemd-scopes`, `SystemdScopes`. `witty-pty`'s `ScopedPtySpawner`
  takes the port. Only `apps/server`, which composes the two, and `apps/tray`, which starts windows with
  `spawn_placed`, turn the feature on.

## Alternatives considered
- **A helper program that joins the scope, then runs the shell.** It keeps D-Bus out of the server, but adds a program
  start per terminal, and a missing program or folder is no longer a failed start the server can report.
- **An `OOMPolicy=continue` drop-in for the desktop's unit.** Unit names differ per desktop, and `systemd-oomd` and
  memory accounting would still see one unit.
- **A memory limit, total or per terminal.** Rejected: it would end legitimate work while memory is free.
- **Moving the terminals, the server or the keeper that already run when a new build takes over.** Not done: they stay
  in the unit they were started in. A terminal gets its scope when it is opened again, and the keeper and its servers
  get theirs at the first start after everything was quit.
- **A scope without `PartOf` when the lists cannot be read.** Rejected, as above.
- **Comparing the child's start time before each request,** against the pid race below. It narrows the window without
  closing it.

## Consequences
- **A new tab takes about 16 ms longer.** From the request to the new shell's first output, the median of 20 starts was
  34 ms with scopes (17 to 48 ms) and 18 ms without (17 to 20 ms), taken in turns on two servers of a release build,
  at a load average of 35 on 32 CPUs. The first terminal, whose placement also connects to the bus, took 37 ms, and
  19 ms without. Counting it changes neither median. Updates go out at 60 Hz, so times step by about 17 ms. "Without"
  is the same build with no bus to reach.
- **Accepted limits,** none of which stops a terminal from opening:
  - Starts that overlap can delay each other by up to 1 s: a held child has a copy of the pipe on which another start
    waits for its `exec`.
  - The worker of a cancelled start can take up to 500 ms to return.
  - While a bus accepts no connection, terminals get no scopes and one start in every 30 s waits its 500 ms. A connect
    is given up after 10 s, so scopes are back with the first start after a pause once the bus accepts. Each connect
    given up leaves a thread that waits until the bus accepts it or goes away.
  - The tray waits for each window it starts, and does nothing else until the window is placed or its 500 ms are over.
  - A start cancelled during its placement frees the pid. A request can still go out for it until the deadline, and
    would move another of the user's processes that the kernel has given it to.
  - A held child that something else kills is not noticed: its placement runs out of time and starts the 30 s pause.
  - A keeper started close to the end of the background start's 2 s can pass it by up to 500 ms.
- **Limits of what the scopes protect and when they end:**
  - `systemd-oomd` kills every process of the cgroup it picks. Where it does the killing, a terminal's shell ends with
    the program, and the other terminals run on.
  - A unit tied to the session by neither `PartOf` nor `BindsTo`, and with another name than the two above, such as a
    compositor's service written by hand, gets scopes that outlive logout until the user manager stops.
  - A program in a launcher's scope that outlived its session, such as a tmux server, counts as part of the graphical
    session that is active when it starts Witty.
  - `BindsTo` also stops a unit when the other one ends by itself. `PartOf` follows only a stop or restart by systemd,
    so the scopes then run on.
- A placement that failed shows only in the server's log: the start of a pause at `warn`, the rest at `debug`. The
  process that places the keeper or the server has no log, so the server logs the unit it runs in as it starts.
- Tests: the calls, the hold and the placement run against an in-process bus in the gate. The rest needs a real systemd
  user manager and cgroup v2: `apps/server/tests/memory_kill.rs`, run by `scripts/check-ignored.sh systemd`. Only its
  memory kill test also needs the memory controller and systemd 259, the first to count a unit's memory kills; the
  feature does not. Its test of a window the tray opens also needs `dbus-daemon` and `busctl`: the tray runs on a
  private bus, and a stand-in takes the place of the client.
- NOT MEASURED: systemd before 259, and so the second request without `OOMPolicy` on a real systemd; `systemd-oomd`; an
  actual logout (a test stops the unit that the one Witty started in is bound to, and the scopes end); desktops other
  than the one it was built on, and so a compositor that runs as a user service. What niri's scopes are called and
  have is read from its source.

## Revisions

- 2026-12-31 (#803): a connect to the bus has a time limit. Replaced, in Consequences, in "Accepted limits", the item:

  > - Connecting to a bus that no longer accepts has no time limit. The scopes thread then stays blocked, and terminals get no scopes until the bus accepts or the server restarts. Until then one start in every 30 s waits its 500 ms.

  Why: one bus that stopped accepting for a while took the scopes away until it accepted again or the server restarted.
- 2026-12-31 (#805): a window that the tray opens gets a scope. Replaced, in Decision, in "A scope is `PartOf` every
  unit", the sentence:

  > A terminal's scope copies the list from the server's.

  in "Boundaries", the sentence:

  > Only `apps/server` turns the feature on and composes the two.

  and, in Consequences, in "Limits of what the scopes protect and when they end", the item:

  > - A window opened from the tray runs in the server's scope, because the server starts the tray. So does what that window opens, such as links and files.

  Why: `systemd-oomd` kills all of the cgroup it picks, so a browser opened from such a window could end every terminal.
- 2026-12-31 (#841): a test opens a window from the tray on a real systemd. Replaced, in Consequences, in "Tests", the
  sentences:

  > No test opens a window from the tray on a real systemd: it was done once by hand, with the tray on a private bus. The window ran in the server's scope before the change and in one of its own after it.

  Why: a check done once by hand does not notice a later change.
- 2027-01-01 (#871): a program that niri started is tied to the graphical session. Added, in Decision, the bullet "When
  both lists are empty", and in "Limits of what the scopes protect and when they end" the item on a program that
  outlived its session. Replaced, in Decision, in "A scope is `PartOf` every unit", the words:

  > and what it starts runs in its unit.

  the bullet's first sentence:

  > **A program is not placed when either list cannot be read.**

  and, in Consequences, in "Limits of what the scopes protect and when they end", the item:

  > - A unit tied to the session by neither `PartOf` nor `BindsTo`, such as a compositor's written by hand, gets scopes that outlive logout until the user manager stops.

  Why: niri does not run its programs in its own unit, so the server, the keeper, the tray and the terminals of a Witty
  started from it ran on after logout. Tying every such unit to an active session was rejected: it would end a Witty
  started over ssh or by a lingering service when the user logs out of the desktop.
