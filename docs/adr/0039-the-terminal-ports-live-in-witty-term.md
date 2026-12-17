# 0039. The terminal ports live in witty-term

- Status: Accepted (2026-12-11); superseded in part by 0050 (the keeper's port methods); revised 2026-12-13 (#495, #523); revised 2026-12-16 (#412)
- Date: 2026-12-11
- Deciders: owner, Claude session

## Context
The server drives its terminals through three traits: `TerminalSpawner` starts one, `TerminalIo` controls it and
`TerminalSink` hears from it. With the types their signatures name (`SpawnSpec`, `EmulatorSettings`, `PtyError`, and
`SharedTerm` with its guard `TermGuard`), they lived in `witty-pty`, the adapter that implements them on a real PTY.
So the server's policy named an adapter crate, and a second implementation (the scripted terminals, a keeper's adopted
PTYs, a Windows ConPTY) had to live in that adapter or depend on it.

Standards §1.1 said ports are traits defined in `witty-core`. These cannot be: they name `TermState` (inside
`SharedTerm`, which `TerminalIo::shared` returns) and `TermEvent` (in `TerminalSink::events`), both `witty-term`'s,
and `witty-core` depends on no other workspace crate. Moving `TermState` and `TermEvent` into `witty-core` would move
the engine adapter with them.

The homes weighed:
- **`witty-term`.** It owns the types the ports name, and already depends on `witty-core` (for `StatusReport` and
  `ReportState`; the ports add `TerminalId`). It does no I/O and runs no threads; the ports add neither. It needs a lock
  type for `SharedTerm`.
- **A new ports crate** (`witty-term-ports`). Holds only the traits and depends on `witty-term`. Standards §1.2: a new
  crate needs a reason its neighbours cannot absorb, and `witty-term` absorbs these with one dependency it can carry.
- **Stay in `witty-pty`.** No move, but the server keeps depending on the adapter for its policy types, and every
  future implementation depends on the PTY crate and its `portable-pty`.

## Decision
- **The terminal ports live in `witty_term::ports`:** `TerminalSpawner`, `TerminalIo`, `TerminalSink`, `SpawnSpec`,
  `EmulatorSettings`, `PtyError`, `SharedTerm` and `TermGuard`.
- **`witty-pty` implements them** (`PtySpawner`, `TerminalHandle`, the feed loop) and keeps the scripted spawner
  (`witty_pty::testing`), the shell integration and its own `InstallError`. It re-exports no port.
- **Callers import the ports from `witty-term`;** only a composition root (`apps/*`, `tools/*`) or a test names
  `PtySpawner`. `witty-server` keeps a normal dependency on `witty-pty` for the shell integration (`config.rs`,
  `router/terminals/shells.rs`) and for `testing.rs`.
- This is the first instance of ADR-0056's rule for where a port lives; standards §1.1 states that rule and names these
  ports as an example of it.

## Alternatives considered
- **A new ports crate.** One more crate and manifest for eight items, with no dependency `witty-term` cannot take.
- **Staying in `witty-pty`.** Policy keeps naming an adapter crate; a ConPTY or keeper implementation would depend on
  the Unix PTY crate.
- **Moving `TermState` and `TermEvent` into `witty-core`.** `witty-core` would gain the engine and its dependency on
  `witty-vt`; it is meant to stay the pure model.

## Consequences
- `witty-term` gains a lock type: `SharedTerm` wraps a `parking_lot::Mutex` (already a workspace dependency, so no new
  external crate). The lock's rules (hold it briefly, never across a send or a PTY write; the router takes none)
  now sit beside the engine they guard.
- Plans in flight that name the old paths rebase onto `witty_term::ports::…`: plan 17 reads the roadmap's shared
  names, which now says `witty_term::ports::SharedTerm`. The imports change; no signature does.
- Only OS-neutral additions belong in these ports, such as the upgrade handoff's `TerminalIo::begin_pause`,
  `await_pause` and `resume` (ADR-0037); their PTY implementations go in `witty-pty`. A method that carries an OS
  handle, such as the keeper's `TerminalSpawner::adopt` (a PTY master and a pidfd) or `TerminalIo::keeper_fds`, does not
  go in `witty-term`: the keeper plan decides its shape (for example an extension trait in `witty-pty`, or an opaque
  handle type). So a ConPTY terminal on Windows stays another implementation of the same ports and needs nothing from
  `witty-pty`'s Unix code.
- A new port that names only `witty-core` types still belongs in `witty-core`.

## Revisions
- 2026-12-13 (#495). Decision, replaced: "Standards §1.1 keeps "ports are traits defined in core", with this exception
  named beside it." Context, replaced: "Standards §1.1 says ports are traits defined in `witty-core`." Why: ADR-0056
  generalised this decision into §1.1's rule for every port, so the terminal ports are an example of the rule, not an
  exception to it.
- 2026-12-13 (#523). Consequences, replaced: "such as the upgrade handoff's `TerminalIo::pause` and `resume`". Why: the
  pause split into a request and a bounded wait, so a server pauses every terminal without a thread each.
- 2026-12-16 (#412). Consequences, replaced: "the router uses `with` only". Why: the router takes no terminal's lock any
  more; what needs one runs on the asking window's session.
