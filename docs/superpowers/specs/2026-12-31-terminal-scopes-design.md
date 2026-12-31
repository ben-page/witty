# A systemd scope per terminal — design

Issue #798. Approved by the owner 2026-12-31: the approach, the policy, and the D-Bus exception to ADR-0021.

## Why

A desktop runs Witty as one systemd user unit whose default is `OOMPolicy=stop`. When the kernel kills one program
for memory in any terminal, systemd stops the unit: every terminal, the server and the keeper end. The keeper
(ADR-0037) cannot help from inside the same unit.

**Goal:** a memory kill in one terminal leaves the server, the keeper, the other terminals and that terminal's shell
running. Memory use shows per terminal.

**Non-goals:** a memory limit, total or per terminal (a cap would end legitimate work while memory is free); moving
terminals that are already open when a new build takes over; systems without systemd or with cgroup v1.

**It has failed if** a terminal opens noticeably later, a slow bus stops one opening, or a program lives longer or
shorter than it does today.

## Approaches

1. **The server asks systemd for a scope, from the launch worker (chosen).** Needs an exception to "the server stays
   free of D-Bus" (ADR-0021). Its reason, a bus stall beside terminal I/O, does not apply: the call is made on a
   thread of its own, with a time limit, and the router never waits on it beyond a start's own limit.
2. **A helper program that joins the scope and then runs the shell.** Keeps the rule. Adds a program start per
   terminal, and a missing program or folder is no longer a failed spawn the server can report.
3. **Ship an `OOMPolicy=continue` drop-in.** Unit names differ per desktop, and `systemd-oomd` and memory accounting
   still see one unit.

The keeper stays. A scope decides which group a process is counted in; it holds no PTY open.

## Design

**Terminals.** Each terminal's program gets its own transient scope, `witty-terminal-<id>-<nonce>.scope`.

**No race.** The forked child reports its pid and waits before `exec`. It is released once `/proc/<pid>/cgroup` names
the scope. systemd's reply is not enough: in 14 of 15 trials it came before the move.

**Bound.** Placement has 500 ms. After that, or on any error, the program starts where it is, as today. After a bus
that cannot be reached or does not answer, no placement is tried for 30 s, so a restore of many terminals does not
pay the wait each time. The child also releases itself after 1 s. (Measured on a loaded machine: 10 to 70 ms.)

**Scope properties.** `PIDs`, `Description`, `CollectMode=inactive-or-failed`, `TimeoutStopUSec` 10 s (as desktop app
units have), `OOMPolicy=continue`, and `PartOf` copied from the unit the server runs in. systemd before 253 has no
`OOMPolicy` for scopes and does not stop them on a memory kill: a refused call is tried once more without it.

**Lifetime.**
- Witty never stops a scope. Closing, quitting, a crash and an upgrade signal the same processes as today, and a
  program that left the terminal's session lives on as today. A scope goes when its last process does.
- Copying `PartOf` (`graphical-session.target` for desktop apps) keeps logout ending what it ends today.
- One change, for the better: stopping the unit of the window that came first no longer ends the server.

**The server and the keeper** share a scope, `witty-server-<nonce>.scope`, with the same properties. The starter
places the keeper (or the server, when it starts without one) the same way, and servers inherit it. Without this, a
memory kill of a window or a Git process in the first window's unit would still end every terminal.

**When scopes are used.** All of these hold; otherwise terminals start as today:
- Linux, with this process in cgroup v2 below `user@<uid>.service`. In a login session's own scope
  (`session-N.scope`, a compositor started from a console) programs can outlive the user manager, and moving them
  would end them with it.
- The bus is `$XDG_RUNTIME_DIR/bus`, never `DBUS_SESSION_BUS_ADDRESS`, which can name a private or an ended bus. A
  sandboxed build with its own runtime folder therefore never reaches the user's systemd.
- The bus sees this process under the pid it has for itself. In a container with its own pids, a pid sent to systemd
  could name an unrelated process.

**Boundaries.** `witty-dbus` holds systemd's names and calls. `witty-platform` holds the port (`ProcessScopes`), the
held spawn and the systemd implementation, behind a feature only `apps/server` enables. `witty-pty` takes the port.
The `witty-server` crate, `witty-core` and the keeper are unchanged and link no D-Bus.

## Done when

A test runs a program over a memory limit in one terminal, and the server and a second terminal are still running
afterwards. It fails on the build before this change. It needs a real systemd user manager, so it is an ignored test
run by `scripts/check-ignored.sh systemd`; everything else is tested against the in-process fake bus in the gate.
