# 0045. The tray helper's restarts, revivals and session bus

- Status: Accepted; revised 2026-12-15 (#624)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0026 restarts the tray helper when its process ends unsuccessfully, and says "A goodbye still means never again for
this server's life." Three things that shipped on 2026-12-09 and 2026-12-10 changed that, and were recorded as
amendments on the status lines of ADR-0026 and ADR-0030:
- A helper that said goodbye because the file turned both of its features off was never started again when the file
  turned one back on.
- A helper whose session bus went away, or whose server sent it a message it refused, ended successfully and was not
  restarted; so was one whose connection the server dropped when its queue overflowed (#250).
- A server outlives a login session, but the helper took the server's own `DBUS_SESSION_BUS_ADDRESS`, so after a new
  login it connected to a bus that no longer existed, said goodbye and stayed gone (#304). ADR-0030 had deferred
  taking session variables from the launching window, a wire change.

## Decision
This supersedes ADR-0026's "A goodbye still means never again for this server's life." and ADR-0030's "Taking them
from the launching client (they differ per window) needs a wire change and is deferred to a follow-up issue." It is
the record of what ADR-0026's and ADR-0030's bodies say of these changes.

- **A window sends its session variables on `Attach`**: `DISPLAY`, `WAYLAND_DISPLAY`, `SSH_AUTH_SOCK` and
  `DBUS_SESSION_BUS_ADDRESS` (`ClientEnv`, protocol 18). Only the bus address is used, by the helper; shells still get
  the server's own (#294).
- **Every launch is given the bus address of the latest window that sent one**; until a window has sent one, the helper
  keeps the server's environment. A running helper is never restarted for a new address: it may serve another login
  that is still live.
- **The helper ends unsuccessfully, without a goodbye, when its session bus connection ends or its reader refuses a
  server message**, so ADR-0026's rule starts it again. A server that hangs up, `WindowClosed` and a goodbye end it
  successfully.
- **The server's own helper, when the server dropped its connection, is started again when its process ends**, even
  successfully, unless it said goodbye.
- **The server tells its own helper's connection from a `witty-tray` started by hand by a launch token.** Each launch
  gets a fresh random one: the launcher puts it in the helper's environment (`WITTY_TRAY_LAUNCH_TOKEN`), and the tray
  sends it when it attaches (`AttachTo::Tray { launch_token }`, protocol 32). A tray that sends none, or one that is not
  the latest launch's, counts as hand-started. The rules here (a goodbye, a dropped connection, an unsuccessful end) act
  only on the own helper's connection and process; a hand-started tray's goodbye and overflow change nothing. While a
  hand-started tray is attached, no helper is launched (#121), and its leaving launches nothing itself: the next launch
  rule that fires does. The own helper's connection never blocks a launch, so an unsuccessful end starts the helper
  again at once even when the server hears it before that connection's end. The token identifies a launch, not a user:
  every peer is already checked to be this user.
- **A goodbye is forgotten** when a reload turns the file from wanting no helper to wanting one (`[tray] enabled` or
  `[notifications] enabled`; a reload that leaves it on changes nothing, ADR-0042), and, while the file wants a helper,
  when a window attaches naming any session bus address, before or during a launch that then says goodbye. A window
  that names no address revives nothing. After the reload, the helper is started if a window with a workspace is open,
  else by the next one. After a window names a bus (an Overview-only window included), it is started if a window with
  a workspace has attached at any time in the server's life, else by the next one. Either way, if the process that said
  goodbye still runs, the start waits for it to end.
- Every launch counts against ADR-0021's budget of 3 per 10 minutes, and `WITTY_TRAY=0` still wins.

## Alternatives considered
- **Revive only for an address that differs from the last.** Rejected: on systemd the address is the same path in
  every login, so the comparison would never fire. A goodbye while the file wants a helper means it found nothing to
  serve, most often no bus; a window naming one is evidence that one may exist now.
- **Restart a running helper for a new address.** Rejected: the old login may still be live and served by it.
- **Match the socket's peer credentials against the launched child's pid.** Rejected: `SO_PEERCRED` is Linux-only, and
  a token works on every platform Witty targets.
- **Count attached trays without telling them apart, and try a launch owed by the helper's failed end when the next
  tray leaves.** Rejected: the next tray to leave may be a hand-started one, and a hand-started tray's goodbye and
  overflow would change the own helper's state.
- **Apply the session variables to shells now.** Deferred to #294.

## Consequences
- Code: `Helper::session_bus_seen`, `said_goodbye`, `file_wants_changed`, `tray_attached`, `connection_dropped` and
  `ended`, and `TrayKind` (`crates/witty-server/src/helper.rs`); `tray_command` (`apps/server/src/tray_helper.rs`);
  `launch_token::parse` (`apps/tray/src/launch_token.rs`); `succeeded` (`apps/tray/src/exit.rs`); `ClientEnv`
  (`crates/witty-protocol/src/messages/launch.rs`) and `client_env` (`apps/client/src/args.rs`).
- Tests in `crates/witty-server/src/helper.rs`: `the_first_launch_gets_the_windows_address`,
  `the_latest_address_is_used_at_the_next_launch_and_none_keeps_it`,
  `a_running_helper_is_not_started_again_for_a_new_address`,
  `a_window_with_a_different_address_revives_a_helper_that_said_goodbye`, `a_window_with_the_same_address_revives_it_too`,
  `a_window_with_no_address_does_not_revive_it`,
  `a_window_that_names_a_bus_while_a_launch_runs_revives_it_when_it_says_goodbye`,
  `a_different_address_does_not_revive_it_when_the_file_does_not_want_a_helper`, `a_revival_still_obeys_the_respawn_budget`,
  `file_wants_restarts_a_helper_that_said_goodbye_once`, `a_reload_that_leaves_it_on_is_not_a_change`,
  `a_helper_the_server_dropped_is_started_again` and `a_dropped_helper_that_said_goodbye_is_not_started`; for the
  launch token, `a_tray_with_the_latest_launchs_token_is_the_own_helper_and_any_other_is_hand_started`,
  `the_own_helpers_failed_end_launches_at_once_while_its_connection_is_attached` and
  `the_own_helper_failing_while_a_hand_started_tray_is_attached_launches_nothing`. Elsewhere:
  `a_windows_session_bus_reaches_the_helper_launch`, `tray_off_then_on_restarts_the_helper_once` and
  `reloads_that_leave_it_on_do_not_restart_the_helper` (`crates/witty-server/tests/overview.rs`);
  `exit_code_follows_why_the_helper_ended` (`apps/tray/src/exit.rs`); `a_lost_bus_ends_the_loop_without_a_goodbye`
  (`crates/witty-tray/src/service/tests/ends.rs`).
- The two revival paths check different things: the reload asks whether a window with a workspace is open now
  (`Connections::has_windows`), the bus-naming path only whether one ever attached (`Helper::ensure`'s
  `window_attached_once`). `an_overview_window_naming_a_bus_revives_a_helper_that_said_goodbye`
  (`crates/witty-server/src/router/helper_tests.rs`) pins an Overview-only window's revival; it holds by
  `Router::attach`, which calls `session_bus_seen` for every attach but the tray's.
- Cost: with no tray host and notifications off, each window attach can start a helper that says goodbye again, at
  most the budget's 3 per 10 minutes.
- A server that always sends a message the helper refuses uses up the budget; then the tray stays off.
- After a hand-started tray leaves with windows open, the icon is missing until the next window with a workspace
  attaches or the file turns the helper on.
- A launch whose token cannot be made (the OS supplies no random bytes) counts against the budget and starts nothing.

## Revisions

- 2026-12-15 (#624): added, in Decision, the bullet on the launch token, in Alternatives considered, the two on peer
  credentials and on counting trays, and, in Consequences, the last two bullets. Replaced, in Decision:

  > - **A helper whose connection the server dropped is started again when its process ends**, even successfully, unless
  >   it said goodbye.

  Why: the server counted tray connections without knowing which was its own helper's, so a hand-started tray's goodbye
  and overflow changed the helper's state, and a launch owed by the helper's failed end waited for the next tray to
  leave, which might be the hand-started one.
