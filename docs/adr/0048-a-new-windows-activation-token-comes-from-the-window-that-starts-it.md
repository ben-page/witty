# 0048. A new window's activation token comes from the window that starts it

- Status: Accepted; revised 2026-12-13 (#448); revised 2026-12-13 (#477)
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

- **A window that starts another window asks its window's token source for the new window's token**: the window
  session's `TokenSource` (Wayland), or the toolkit's tokens where the session has none (X11, whose toolkit token is
  the new process's startup id and carries the last input time; ADR-0038).
- **A window has one token request in flight.** Launches, reveals and the window's own raise after it claims a tab
  another window dropped share it: a new request replaces the one in flight, and the replaced request's answer is
  delivered to no one, so none takes another's token. Launches queue, and only the oldest asks; a reveal is one slot,
  and a newer one replaces it; the own raise is one slot, and a claim while it waits joins it. A waiting reveal asks
  first, then the own raise, then the oldest launch. Each goes without
  a token after `TOKEN_WAIT` (300 ms); an answer that breaks the token rule is dropped and counts as none.
- **Raising a window on X11 is required before the first public release** (#448). X11 windows raise through the X11
  session's `Activator` (ADR-0038).

## Alternatives considered
- **The toolkit's token for a new window.** winit sends no input serial with its request, so focus-stealing prevention
  ignores it.
- **One request in flight per purpose.** Two requests on one surface could cross: a late answer would raise the wrong
  window.
- **Attention only on X11 for the first release.** Rejected by the owner.

## Consequences
- Code: the `TokenSource` and `Activator` contracts (`crates/jetty-platform/src/window.rs`); the token wait both share
  (`crates/jetty-ui/src/token_wait.rs`); the toolkit's tokens (`crates/jetty-ui/src/app/toolkit_tokens.rs`);
  `RaiseUi::token_step` and the reveal slot (`crates/jetty-ui/src/app/raise.rs`); the launch queue
  (`crates/jetty-ui/src/app/windows.rs`).
- Tests: `a_launch_and_a_reveal_never_share_a_token`, `a_launch_and_a_reveal_never_share_a_late_token`,
  `a_replacing_reveal_asks_again_and_a_queued_launch_does_not` and `a_scripted_activator_serves_a_reveal`
  (`raise.rs`); `a_launch_waits_for_its_token_then_goes_without` and `second_launch_waits_for_the_first_token`
  (`crates/jetty-ui/src/app/windows/tests.rs`);
  `an_invalid_answer_is_dropped_and_still_answers_its_request` (`toolkit_tokens.rs`).
- A window that claims a dropped tab asks its own token source, not the dropping window's: on X11 its toolkit token
  carries its connection's last input time (the pointer entering it as the drag's grab ends), on Wayland the session's
  token carries the enter's serial. Tests: `a_claim_raise_and_a_reveal_never_share_a_token` and
  `claiming_a_dropped_tab_raises_with_a_token_and_sends_no_focus` (`raise.rs`). Not yet checked by hand on a window
  manager.
- New Window, Move Tab to New Window and a tab dropped outside were checked by hand on KWin Wayland (focus stealing
  prevention at High), nested mutter, and KWin on X11 (#434, #448).

## Revisions
- 2026-12-13 (#448): X11 windows get tokens from the toolkit and raise through an X11 `Activator`; a token that
  breaks the rule no longer cuts the wait short. Replaced:

  in Decision, first bullet:
  > - **A window that starts another window asks its own `Activator` for the new window's token**, and uses the toolkit's
  >   only when it has no `Activator` (on X11 the toolkit's token is the new process's startup id).

  in Decision, second bullet, its last sentence:
  > Each goes without
  >   a token after `TOKEN_WAIT` (300 ms), or at once when the answer breaks the token rule.

  in Decision, third bullet:
  > - **Raising a window on X11 is required before the first public release** (#448). Until an X11 `Activator` exists, X11
  >   asks for attention.

  in Consequences, first bullet's opening:
  > - Code: the `Activator` contract (`crates/jetty-platform/src/window.rs`); the token wait both share
  >   (`crates/jetty-ui/src/app/token_wait.rs`);

  in Consequences, the tests bullet's end:
  > `an_answer_breaking_the_token_rule_runs_the_launch_at_once_without_one` and
  >   `second_launch_waits_for_the_first_token` (`crates/jetty-ui/src/app/windows/tests.rs`).

  in Consequences, last two bullets:
  > - Only New Window on KWin with focus stealing prevention at High has been checked by hand; Move Tab, a tab dragged
  >   out, and GNOME are #434.
  > - #448 stays open until X11 raises windows; the first public release waits for it.

  Why: the X11 session raises with the toolkit's startup id, whose time comes from the window's input; a window's
  launches take their token from its token source, not from whether it has an `Activator`.
- 2026-12-13 (#477): a window that claims a dropped tab raises itself with a token from its own token source, sharing
  the one request. Replaced, in Decision, second bullet:
  > Launches and reveals share it: a new request replaces the one in
  >   flight, and the replaced request's answer is delivered to no one, so a launch and a reveal never take each other's
  >   token. Launches queue, and only the oldest asks; a reveal is one slot, and a newer one replaces it.

  Added, replacing no text: the Consequences bullet on the claiming window's token.
  Why: the claim sent `ViewportCommand::Focus`, which winit sends on X11 with `CurrentTime`; it now raises like every
  other raise, so its token request joins the window's one request in flight.
