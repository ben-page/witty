# 0050. The keeper as built

- Status: Accepted; revised 2026-12-15 (#440, #441, #442); revised 2026-12-18 (#445)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0037 decided that a per-user keeper holds every terminal's PTY master so the programs outlive a server crash, and
ADR-0039 left the shape of the keeper's OS-handle port methods to the keeper's plan. Building the keeper (#372) settled
what ADR-0037 left open: a start with no keeper, a server that keeps crashing, logout, a keeper that goes away, a
keeper of another version. These were recorded as amendments on the status lines of ADR-0037 and ADR-0039 (2026-12-11).

## Decision
This supersedes, in ADR-0037: "`witty-server`'s background start asks the keeper to start the server … instead of
putting itself in the background" (it may now start without one); "the keeper starts a new server straight away" (now
bounded); "It exits when it holds no terminal and runs no server" (logout adds a way); and "changes only by new
messages" (now with the lower of two versions spoken). In ADR-0039 it supersedes "A method that carries an OS handle
… does not go in `witty-term`: the keeper plan decides its shape".

- **A background start that no working keeper takes starts the server without one**, with one warning line on the
  starter's stderr: no keeper found or answering within the start's 2 s, a keeper of another protocol or user, or a
  start the keeper cannot take. A keeper of protocol 3 or later takes the environment in a memory file beside the start,
  up to 16 MiB (`KEEPER_MAX_ENV`). A start falls back when its environment is over that, when the keeper is older and
  the start is over the 64 KiB packet cap, or when no memory file can be made and the start is over the cap. That server
  works the same; its terminals do not outlive a crash.
- **The starter gives that server the cause: `--foreground --no-keeper <why>`**, where `--keeper` goes, never both, and
  hidden like it. The server logs the cause at `warn`, so `server.log` holds what the starter only printed. The flag
  describes one start: it is not stored, and no upgrade or restart carries it. Only a server linked to a keeper can hand
  over, and the keeper starts the new one with `--keeper`. The keeper reruns only command lines with `--keeper`; a
  server without one is next started by the starter, which decides afresh.
- **A crashed server is restarted at most 3 times in 600 s**; past that the terminals stay held for the next server
  started.
- **`SIGTERM` (logout) stops restarts**, and once no server runs, the keeper lets every terminal it holds go (its
  program gets its hangup) and exits.
- **A server whose keeper goes runs on without one** and never uses a later keeper, which would not be its parent.
- **Crash protection being off is a lasting state of the server, and its windows are told.** It is off from the start
  in a server that should have a keeper and is not linked to one (started with `--no-keeper`, or with `--keeper` and
  not connected), and from the moment the keeper of a linked server goes. One notice tells the windows open then, or
  the next to attach when there is none, never the tray. Every Overview carries the state, and shows it as its first
  row for as long as it lasts. A server with neither flag (`--foreground` run by hand, a platform with no keeper) says
  nothing.
- **What it says depends on the reason.** After a lost keeper, a restart turns protection back on, and the text says
  what that costs. After a start without one a restart may not help (`witty-keeper` is not installed, or an older keeper
  still runs), so the text names the log instead.
- **The Overview row cannot be dismissed and has no restart button.** It is one row, it is true while it shows, and it
  is the only sign a window opened later gets. A button would put "end every program" beside a warning about losing
  programs; leaving it out is the owner's choice for now.
- **A connection speaks the lower of the two sides' keeper protocol versions**, and a reader skips a packet it cannot
  decode.
- **A terminal taken over after a crash has no shell-integration nonce**, which lived only in the dead server: its marks
  are tracked but never trusted for the rest of its life, so its commands are not offered to re-run (#426).
- **The keeper's port methods live in `witty_term::ports` as `#[cfg(unix)]` items**: `TerminalSpawner::adopt`,
  `AdoptSpec` and `TerminalIo::keeper_fds`. Both methods are required. Wrappers forward them to preserve crash
  protection and recovery. An implementation without the corresponding capability returns `Unsupported`.
  A ConPTY terminal still needs nothing from the Unix code.

## Alternatives considered
- **Refuse to start without a keeper.** A missing or broken keeper would stop Witty starting at all.
- **Restart a crashing server without a bound.** A server that crashes at start would loop; the bound mirrors the tray
  helper's (ADR-0021).
- **An extension trait in `witty-pty`, or an opaque handle type (ADR-0039's options).** The server would name an
  adapter crate, or every implementation would convert handles; `#[cfg(unix)]` methods cost a ConPTY port nothing.
- **Read "no `--keeper`" as "no keeper".** A server run by hand with `--foreground`, and every server on a platform with
  no keeper, would warn of something nobody can put right.
- **A row that can be dismissed.** It needs a stored mark per window or per server, and the state is hidden again.
- **The notice in every window that opens.** Someone without `witty-keeper` would read it each time they open a window;
  the row says it there.

## Consequences
- Code: `start_in_background` (`apps/server/src/daemon.rs`), and `KeeperStartError` and `start_request`
  (`apps/server/src/daemon/keeper.rs`); `DAEMON_WAIT`; `MAX_RESTARTS` and `RESTART_WINDOW` (`apps/keeper/src/table.rs`);
  the keeper's rules (`apps/keeper/src/main.rs`); `KeeperLink` (`apps/server/src/keeper.rs`); `KeeperArg` and
  `NO_KEEPER_ARG` (`apps/server/src/log.rs`); `ServerConfig::crash_protection_off` and `crash_protection_ends`
  (`crates/witty-server/src/config.rs`, `crates/witty-server/src/router/crash_protection.rs`); the text,
  `CrashProtectionOffView::lines` (`crates/witty-protocol/src/messages/views.rs`); `KEEPER_PROTO`,
  `KEEPER_MAX_PACKET` and `KEEPER_MAX_ENV` (`crates/witty-protocol/src/keeper.rs`); the required port methods
  (`crates/witty-term/src/ports/spawn.rs`);
  `CommandState::apply` (`crates/witty-core/src/command.rs`).
- Tests: `a_missing_keeper_falls_back_to_a_plain_start`, `a_large_environment_still_starts_through_the_keeper`,
  `a_start_without_a_keeper_tells_its_first_window`, `only_a_server_that_should_have_a_keeper_says_it_has_none` and
  `a_restart_after_the_keeper_died_turns_protection_back_on` (`apps/server/tests/keeper.rs`);
  `the_no_keeper_argument_carries_its_cause` (`apps/server/src/log/tests.rs`);
  `a_start_with_no_memory_file_names_why` (`apps/server/src/daemon/keeper/tests.rs`);
  `a_killed_server_is_replaced_and_its_shell_keeps_running` and
  `after_sigterm_a_keeper_left_without_a_server_lets_its_terminals_go` (`apps/server/tests/crash.rs`);
  `the_fourth_crash_in_600_s_waits` and `stopping_restarts_with_no_server_lets_every_terminal_go`
  (`apps/keeper/src/table/tests.rs`); `sigterm_with_terminals_held_and_no_server_lets_them_go_and_exits`
  (`apps/keeper/src/keeper/tests/exits.rs`); `a_lost_keeper_tells_each_window_open_once`
  (`crates/witty-server/tests/keeper.rs`) and `with_no_window_open_the_first_to_attach_is_told`
  (`crates/witty-server/src/router/crash_protection/tests.rs`); `a_connection_speaks_the_lower_version`
  (`crates/witty-protocol/tests/keeper.rs`); `a_server_connection_skips_a_packet_it_cannot_read`
  (`apps/keeper/src/conn/tests.rs`) and `a_packet_the_link_cannot_read_is_skipped` (`apps/server/src/keeper/tests.rs`);
  `unarmed_terminal_tracks_but_never_trusts` (`crates/witty-core/src/command.rs`).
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
- 2026-12-15 (#441, #442). Decision, "A background start that no working keeper takes starts the server without one",
  replaced: "with one warning line: no keeper found". Decision, replaced: "**A server whose keeper goes runs on without
  one**: it tells each window open then, once, and never uses a later keeper, which would not be its parent." And in
  Consequences, the code replaced: "`KeeperLink` and `KEEPER_LOST_NOTICE` (`apps/server/src/keeper.rs`,
  `crates/witty-server/src/keeper.rs`)". Why: the warning line reached nobody when a window started the server, and the
  one notice for a lost keeper reached only the windows open then, so programs ran unprotected with nothing saying so.
- 2026-12-18 (#445). The Decision replaced "Their default methods answer `Unsupported`; `witty-pty` overrides them for
  its PTYs, so a ConPTY terminal still needs nothing from its Unix code."
  Alternatives considered replaced "`#[cfg(unix)]` defaults cost a ConPTY port nothing."
  Consequences replaced "the port defaults". A missing method in a wrapper could silently leave a terminal
  unprotected or cause the server to close an orphan.
