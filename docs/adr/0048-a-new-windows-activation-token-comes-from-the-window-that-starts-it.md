# 0048. A new window's activation token comes from the window that starts it

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
ADR-0021 gave windows an `Activator` (xdg-activation with the latest input serial) for `Reveal`, `ShowOverview` and
`OpenOverview`, and accepted that "X11 asks for attention only". A window that started another window (New Window,
Move Tab to New Window, a tab dropped outside every window) still asked the toolkit for the new window's token, which
carries no input serial, so compositors with focus-stealing prevention opened it unfocused; and a launch and a reveal
could each take the other's token (#219). On 2026-12-11 the owner decided that raising on X11 is required before the
first public release (#448). Both were recorded as an amendment on ADR-0021's status line.

## Decision
This supersedes ADR-0021's "(X11 asks for attention only)" and its Consequence "X11 gets attention only", as accepted.

- **A window that starts another window asks its own `Activator` for the new window's token**, and uses the toolkit's
  only when it has no `Activator` (on X11 the toolkit's token is the new process's startup id).
- **A window has one token request in flight.** Launches and reveals share it: a new request replaces the one in
  flight, and the replaced request's answer is delivered to no one, so a launch and a reveal never take each other's
  token. Launches queue, and only the oldest asks; a reveal is one slot, and a newer one replaces it. Each goes without
  a token after `TOKEN_WAIT` (300 ms), or at once when the answer breaks the token rule.
- **Raising a window on X11 is required before the first public release** (#448). Until an X11 `Activator` exists, X11
  asks for attention.

## Alternatives considered
- **The toolkit's token for a new window.** winit sends no input serial with its request, so focus-stealing prevention
  ignores it.
- **One request in flight per purpose.** Two requests on one surface could cross: a late answer would raise the wrong
  window.
- **Attention only on X11 for the first release.** Rejected by the owner.

## Consequences
- Code: the `Activator` contract (`crates/jetty-platform/src/window.rs`); the token wait both share
  (`crates/jetty-ui/src/app/token_wait.rs`); `RaiseUi::token_step` and the reveal slot (`crates/jetty-ui/src/app/raise.rs`);
  the launch queue (`crates/jetty-ui/src/app/windows.rs`).
- Tests: `a_launch_and_a_reveal_never_share_a_token`, `a_launch_and_a_reveal_never_share_a_late_token`,
  `a_replacing_reveal_asks_again_and_a_queued_launch_does_not` and `a_scripted_activator_serves_a_reveal`
  (`raise.rs`); `a_launch_waits_for_its_token_then_goes_without`,
  `an_answer_breaking_the_token_rule_runs_the_launch_at_once_without_one` and
  `second_launch_waits_for_the_first_token` (`crates/jetty-ui/src/app/windows/tests.rs`).
- Only New Window on KWin with focus stealing prevention at High has been checked by hand; Move Tab, a tab dragged
  out, and GNOME are #434.
- #448 stays open until X11 raises windows; the first public release waits for it.
