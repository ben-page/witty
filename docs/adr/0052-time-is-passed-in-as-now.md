# 0052. Time is passed in as `now`; the server reads the clock once per loop iteration

- Status: Accepted
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
The standards named a `Clock` port in `jetty-core` (§1.1's port list and §3's determinism bullet), and none existed:
`git grep -nE "trait Clock" crates` finds nothing (#192). Core's state machines already took the moment as an
argument. The router, though, read `Instant::now()` wherever it needed the time, so its tests waited on real time and
flaked under load (#249). Two ways out: add the port and thread it through the server and every state machine, or
write down what the code does and make the router read the clock once per turn.

## Decision
Time is passed in as `now`; the server reads the clock once per loop iteration.

- **No `Clock` port.** `jetty-core` reads no clock. A function or state machine that needs the time takes it as an
  argument: an `Instant`, a `Duration` from an epoch the caller holds, or `UnixSeconds` for wall-clock stamps.
- **The router reads both clocks once per turn**, as its wait ends: `Moment::read`
  (`crates/jetty-server/src/router/moment.rs`) returns the monotonic `Instant` (deadlines, the status clock) and the
  wall clock as `UnixSeconds` (Recently closed stamps). Everything the turn calls is to take its time from that `Moment`
  and read no clock itself (breach: #479). A test chooses both clocks by building a `Moment`. Outside the turns the
  router may read the clock itself only where no turn runs: the exit's bounded waits after the loop has ended
  (`router/exit.rs`) and the workspace-name seed, read once before the first turn (`name_seed`, `router.rs`).
- **The rule covers every server loop, not only the router's:** a window's session thread reads its clock once per
  iteration, and its pacer and every terminal it pushes in that iteration are to take that `now` (breach: #479).
- **An adapter thread that times its own work** (a PTY reader, the context host, the git runner, the config writer)
  reads the clock on that thread. Where a test must choose the time, the seam belongs to the adapter, not to core:
  the PTY reader's `Source::now` (`crates/jetty-pty/src/feed.rs`) and `GitConfig::now`
  (`crates/jetty-context/src/git.rs`).
- **`jetty-platform`'s clock** (`crates/jetty-platform/src/unix/time.rs`, until 10499e23 `clock.rs`) is not a
  `Clock` port. `monotonic_ns` reads `CLOCK_MONOTONIC` as plain nanoseconds, a value that `std::time::Instant` reads
  too but does not expose, so a stamp taken in the server and one taken in a client compare directly: it exists for
  the latency trace's stamps (`crates/jetty-server/src/latency.rs`, `crates/jetty-ui/src/latency.rs`,
  `tools/jetty-latency-probe`). `next_local_midnight` takes `now` as an argument and returns the next local midnight
  through the C library's time zone rules (the tray's daily timer).

## Alternatives considered
- **A `Clock` trait in `jetty-core`, injected into the server.** Every state machine and the router would carry a
  clock object to read when it chose, so a turn could still see several different times. Passing `now` gives tests
  the same control with no object to thread through, and one reading per turn means every timer and stamp in a turn
  agrees.
- **Leave the reads where they were.** Router tests keep waiting on wall-clock time (#249).

## Consequences
- Standards §1.1 (the port list) and §3 (deterministic tests) state this rule.
- A test sets the time by building a `Moment` or passing `now`; none sleeps to move a clock.
- A new clock read inside a server loop's iteration is a bug: the value comes from the iteration's reading.
- A new timed component takes `now` in its methods; it does not get a clock.
- Open breaches, recorded when this was accepted: #479 (the router reads the clock per terminal in
  `PendingEvents::take` and per key for the latency trace's stamp; the session thread reads it per terminal pushed).
  Whether a trace-only stamp is exempt is the owner's question in that issue; until a later ADR says so, it is not.
