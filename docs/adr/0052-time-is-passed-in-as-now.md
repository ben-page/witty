# 0052. Time is passed in as `now`; the server reads the clock once per loop iteration

- Status: Accepted; revised 2026-12-16 (#479); revised 2026-12-18 (#39)
- Date: 2026-12-12
- Deciders: owner, Claude session

## Context
The standards named a `Clock` port in `witty-core` (§1.1's port list and §3's determinism bullet), and none existed:
`git grep -nE "trait Clock" crates` finds nothing (#192). Core's state machines already took the moment as an
argument. The router, though, read `Instant::now()` wherever it needed the time, so its tests waited on real time and
flaked under load (#249). Two ways out: add the port and thread it through the server and every state machine, or
write down what the code does and make the router read the clock once per turn.

## Decision
Time is passed in as `now`; the server reads the clock once per loop iteration.

- **No `Clock` port.** `witty-core` reads no clock. A function or state machine that needs the time takes it as an
  argument: an `Instant`, a `Duration` from an epoch the caller holds, or `UnixSeconds` for wall-clock stamps.
- **The router reads both clocks once per turn**, as its wait ends: `Moment::read`
  (`crates/witty-server/src/router/moment.rs`) returns the monotonic `Instant` (deadlines, the status clock) and the
  wall clock as `UnixSeconds` (Recently closed stamps). Everything the turn calls takes its time from that `Moment`
  and reads no clock itself: the overflow warning's pacing in `PendingEvents::take`, and the time a terminal taken over
  parses its screen at (`AdoptSpec::now`), are passed in. A test chooses both clocks by building a `Moment`. Outside
  the turns the router may read the clock itself only where no turn runs: the workspace-name seed, read once before the
  first turn (`name_seed`, `router.rs`).
- **The rule covers every server loop, not only the router's:** a window's session thread reads its clock once per
  iteration (`self.epoch.elapsed()`), and its pacer and every terminal it pushes in that iteration take that `now`
  (the epoch plus it), so one push gives every terminal the same time.
- **A reading that stays, by what it is for:**
  - *A measurement.* The latency trace's stamps (`Router::key_clock`, the session's `queued` and `pushed` stamps) are
    read only with `WITTY_LATENCY_TRACE=1` and are not times the server acts on. A turn's reading would add the wait
    before the turn to a key's measured latency, which is what the stamp must exclude.
  - *A blocking wait's own bound.* A wait that runs past the turn or the iteration that began it reads the clock for
    its deadline, since a reading made before it would not advance while it waits: the exit's waits
    (`router/exit.rs`), the old server's wait for its writers (`router/takeover/old.rs`) and the pause's bound
    (`Gate::pause`, `witty-pty`).
  - *A read's deadline on a connection's own thread.* `HandshakeReader::read` (`listener/handshake.rs`) compares the
    clock with one deadline through Hello, Attach and any refusal drain. That thread has no loop iteration. The
    handshake arms its deadline on that thread and removes the wrapper before handing the reader to the client.
- **An adapter thread that times its own work** (a PTY reader, the context host, the git runner, the config writer)
  reads the clock on that thread. Where a test must choose the time, the seam belongs to the adapter, not to core:
  the PTY reader's `Source::now` (`crates/witty-pty/src/feed.rs`) and `GitConfig::now`
  (`crates/witty-context/src/git.rs`).
- **`witty-platform`'s clock** (`crates/witty-platform/src/unix/time.rs`, until 10499e23 `clock.rs`) is not a
  `Clock` port. `monotonic_ns` reads `CLOCK_MONOTONIC` as plain nanoseconds, a value that `std::time::Instant` reads
  too but does not expose, so a stamp taken in the server and one taken in a client compare directly: it exists for
  the latency trace's stamps (`crates/witty-server/src/latency.rs`, `crates/witty-ui/src/latency.rs`,
  `tools/witty-latency-probe`). `next_local_midnight` takes `now` as an argument and returns the next local midnight
  through the C library's time zone rules (the tray's daily timer).

## Alternatives considered
- **A `Clock` trait in `witty-core`, injected into the server.** Every state machine and the router would carry a
  clock object to read when it chose, so a turn could still see several different times. Passing `now` gives tests
  the same control with no object to thread through, and one reading per turn means every timer and stamp in a turn
  agrees.
- **Leave the reads where they were.** Router tests keep waiting on wall-clock time (#249).

## Consequences
- Standards §1.1 (the port list) and §3 (deterministic tests) state this rule.
- A test sets the time by building a `Moment` or passing `now`; none sleeps to move a clock.
- A new clock read inside a server loop's iteration is a bug unless it is one of the kinds named above; any other
  value comes from the iteration's reading.
- A new timed component takes `now` in its methods; it does not get a clock.

## Revisions
- 2026-12-16 (#479). Decision, "The router reads both clocks once per turn", replaced: "Everything the turn calls is to
  take its time from that `Moment` and read no clock itself (breach: #479)." and "Outside the turns the router may read
  the clock itself only where no turn runs: the exit's bounded waits after the loop has ended (`router/exit.rs`) and the
  workspace-name seed, read once before the first turn". Decision, "The rule covers every server loop", replaced: "and
  its pacer and every terminal it pushes in that iteration are to take that `now` (breach: #479)." Added: the item on
  the readings that stay. Consequences, replaced: "A new clock read inside a server loop's iteration is a bug: the value
  comes from the iteration's reading." (the kinds named above are excepted) and "Open breaches, recorded when this was
  accepted: #479 (the router reads the clock per terminal in `PendingEvents::take` and per key for the latency trace's
  stamp; the session thread reads it per terminal pushed). Whether a trace-only stamp is exempt is the owner's question
  in that issue; until a later ADR says so, it is not." Why: the three breaches are fixed (`PendingEvents::take`, the
  session's push and the adopt path take `now`), and the owner ruled that the latency trace's stamps and a blocking
  wait's own bound are exempt.
- 2026-12-18 (#39). In Decision, "A reading that stays, by what it is for", the following item was replaced.
  The deadline now belongs to the handshake so later reads need no shared deadline lock.

  >   - *A read's deadline on a connection's own thread.* `SharedStream::read` (`client.rs`) compares a deadline with the
  >     clock, and only while the handshake runs (`listener/handshake.rs` sets it, then clears it): that thread has no
  >     loop iteration, and its deadline is armed from a reading made on it.
