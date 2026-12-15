# 0050. The keeper as built

- Status: Accepted; revised 2026-12-15 (#440)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0037 decided that a per-user keeper holds every terminal's PTY master so the programs outlive a server crash, and
ADR-0039 left the shape of the keeper's OS-handle port methods to the keeper's plan. Building the keeper (#372) settled
what ADR-0037 left open: a start with no keeper, a server that keeps crashing, logout, a keeper that goes away, a
keeper of another version. These were recorded as amendments on the status lines of ADR-0037 and ADR-0039 (2026-12-11).

## Decision
This supersedes, in ADR-0037: "`jetty-server`'s background start asks the keeper to start the server … instead of
putting itself in the background" (it may now start without one); "the keeper starts a new server straight away" (now
bounded); "It exits when it holds no terminal and runs no server" (logout adds a way); and "changes only by new
messages" (now with the lower of two versions spoken). In ADR-0039 it supersedes "A method that carries an OS handle
… does not go in `jetty-term`: the keeper plan decides its shape".

- **A background start that no working keeper takes starts the server without one**, with one warning line: no keeper
  found or answering within the start's 2 s, a keeper of another protocol or user, or a start the keeper cannot take.
  A keeper of protocol 3 or later takes the environment in a memory file beside the start, up to 16 MiB
  (`KEEPER_MAX_ENV`). A start falls back when its environment is over that, when the keeper is older and the start is
  over the 64 KiB packet cap, or when no memory file can be made and the start is over the cap. That server works the
  same; its terminals do not outlive a crash.
- **A crashed server is restarted at most 3 times in 600 s**; past that the terminals stay held for the next server
  started.
- **`SIGTERM` (logout) stops restarts**, and once no server runs, the keeper lets every terminal it holds go (its
  program gets its hangup) and exits.
- **A server whose keeper goes runs on without one**: it tells each window open then, once, and never uses a later
  keeper, which would not be its parent.
- **A connection speaks the lower of the two sides' keeper protocol versions**, and a reader skips a packet it cannot
  decode.
- **A terminal taken over after a crash has no shell-integration nonce**, which lived only in the dead server: its marks
  are tracked but never trusted for the rest of its life, so its commands are not offered to re-run (#426).
- **The keeper's port methods live in `jetty_term::ports` as `#[cfg(unix)]` items**: `TerminalSpawner::adopt`,
  `AdoptSpec` and `TerminalIo::keeper_fds`. Their default methods answer `Unsupported`; `jetty-pty` overrides them for
  its PTYs, so a ConPTY terminal still needs nothing from its Unix code.

## Alternatives considered
- **Refuse to start without a keeper.** A missing or broken keeper would stop Jetty starting at all.
- **Restart a crashing server without a bound.** A server that crashes at start would loop; the bound mirrors the tray
  helper's (ADR-0021).
- **An extension trait in `jetty-pty`, or an opaque handle type (ADR-0039's options).** The server would name an
  adapter crate, or every implementation would convert handles; `#[cfg(unix)]` defaults cost a ConPTY port nothing.

## Consequences
- Code: `start_in_background` (`apps/server/src/daemon.rs`), and `KeeperStartError` and `start_request`
  (`apps/server/src/daemon/keeper.rs`); `DAEMON_WAIT`; `MAX_RESTARTS` and `RESTART_WINDOW` (`apps/keeper/src/table.rs`);
  the keeper's rules (`apps/keeper/src/main.rs`); `KeeperLink` and `KEEPER_LOST_NOTICE` (`apps/server/src/keeper.rs`,
  `crates/jetty-server/src/keeper.rs`); `KEEPER_PROTO`, `KEEPER_MAX_PACKET` and `KEEPER_MAX_ENV`
  (`crates/jetty-protocol/src/keeper.rs`); the port defaults (`crates/jetty-term/src/ports/spawn.rs`);
  `CommandState::apply` (`crates/jetty-core/src/command.rs`).
- Tests: `a_missing_keeper_falls_back_to_a_plain_start` and `a_large_environment_still_starts_through_the_keeper`
  (`apps/server/tests/keeper.rs`); `a_start_with_no_memory_file_names_why` (`apps/server/src/daemon/keeper/tests.rs`);
  `a_killed_server_is_replaced_and_its_shell_keeps_running` and
  `after_sigterm_a_keeper_left_without_a_server_lets_its_terminals_go` (`apps/server/tests/crash.rs`);
  `the_fourth_crash_in_600_s_waits` and `stopping_restarts_with_no_server_lets_every_terminal_go`
  (`apps/keeper/src/table/tests.rs`); `sigterm_with_terminals_held_and_no_server_lets_them_go_and_exits`
  (`apps/keeper/src/keeper/tests/exits.rs`); `a_lost_keeper_tells_each_window_open_once`
  (`crates/jetty-server/tests/keeper.rs`); `a_connection_speaks_the_lower_version`
  (`crates/jetty-protocol/tests/keeper.rs`); `a_server_connection_skips_a_packet_it_cannot_read`
  (`apps/keeper/src/conn/tests.rs`) and `a_packet_the_link_cannot_read_is_skipped` (`apps/server/src/keeper/tests.rs`);
  `unarmed_terminal_tracks_but_never_trusts` (`crates/jetty-core/src/command.rs`).
- #426 asks the keeper to carry the nonce and the agent's session id, so a taken-over terminal keeps both.

## Revisions
- 2026-12-15 (#440). Decision, "A background start that no working keeper takes starts the server without one",
  replaced: "no keeper found or answering within the start's 2 s, a keeper of another protocol or user, or a start
  over the 64 KiB packet cap." And in Consequences, the tests replaced:
  "`a_missing_keeper_falls_back_to_a_plain_start`, `a_start_the_keeper_cannot_take_falls_back_to_a_plain_start`,
  `a_killed_server_is_replaced_and_its_shell_keeps_running` and
  `after_sigterm_a_keeper_left_without_a_server_lets_its_terminals_go` (`apps/server/tests/keeper.rs`)". Why: a
  start whose environment was over the packet cap lost the keeper; protocol 3 carries the environment in a memory
  file instead, and the crash tests moved to their own file (#440).
