# View Pacing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A program that changes its title (or its folder, or its status) in a loop costs the server about what a bell
flood does: workspace views and Overviews caused by terminal output go out at most once per frame interval per window,
and the last one always arrives.

**Architecture:**
- **Today (#467).** `Router::term_events` (`crates/jetty-server/src/router/commands.rs`) runs once per router turn and,
  when the focused terminal's tab title changed, calls `refresh(ws)`, which builds and queues a whole workspace view.
  It also marks the Overview stale, and the end-of-turn publish (`router.rs`, `publish_overview` in
  `router/overview_actions.rs`) builds a whole Overview, reading `/proc` for every terminal whose shell reports no
  folder. A title flood makes about 110,000 turns a second, each with one view and one Overview. The `Outbox`
  (`client.rs`) coalesces unwritten views, but a client that reads fast gets them all, and the router has already
  built them.
- **After.** A small pure type, `ViewPace` (`crates/jetty-server/src/router/view_pace.rs`), decides per window, and
  once for the Overview, whether an output-caused send goes now or waits: the first one after a quiet interval goes at
  once (leading edge), later ones inside the interval mark the window pending, and the router flushes pending sends at
  the interval's end (trailing edge). Time comes in as `now`, as `LayoutSaver` (`crates/jetty-server/src/layout_saver.rs`)
  does. The deadline joins `Router::next_wake` (`router/windows.rs`). While a window is pending, an output event does
  no `/proc` read and builds nothing: it sets the title and returns.
- **Only output-caused sends are paced.** A client's own message (a command, an attach, `MarkAllSeen`,
  `SubscribeOverview`) still refreshes at once, and a send that goes at once clears that window's pending mark (it
  carries the latest state). `Sync` flushes everything pending before it queues `Synced`.
- **Not changed:** the wire. `jetty-ui`. The `Outbox`. The session's `PushPacer` (terminal updates). The busy poll.

**Tech Stack:** Rust 1.100, edition 2024; crossbeam-channel 0.5. No new dependency.

**Spec:** issue #467 (`gh issue view 467 --comments`); the issue wins where this plan is silent. The `Sync` contract:
the rustdoc on `ClientMsg::Sync` (`crates/jetty-protocol/src/messages/client.rs`): `Synced` promises nothing about
PTY output, so deferring output-caused pushes keeps the protocol's contract. **Binding:**
`docs/engineering/standards.md` §1 and §3 (time comes in as an argument; no sleeps in tests), ADR-0011 (threads and
channels; the router never blocks), ADR-0006 (vocabulary).

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| The interval | None: one view and one Overview per router turn. | **16 ms, a new `Intervals::view_pace`** (one 60 Hz frame; the session paces terminal updates at 60 Hz by default). A title flood then sends about 60 views and 60 Overviews a second. | Longer (say 100 ms): a title lags up to 100 ms behind its program, visible in a tab. Per-client refresh rates: the router knows none (`Pace` and `FrameDone` stop at the session). |
| What is paced | — | **Workspace views and Overviews caused by a terminal's events** (`term_events`: titles, folders, program status, bells, notifications, shell marks). Everything a client's message causes stays immediate, and so do the busy poll and status timers (already at most twice a second). | Pacing every refresh: a command's view would wait up to 16 ms, and `refresh` also changes visibility and streaming, which must not lag a click. |
| Leading edge | — | **The first output-caused send after a quiet interval goes at once; the rest wait for the interval's end.** A single title change arrives as fast as today, and `the_harness_delivers_what_terminals_send` keeps its timing. | Trailing edge only: every single change waits 16 ms. |
| `Sync` and pending sends | — | **`Router::sync` flushes every pending view and the pending Overview, then queues `Synced`.** The test client's promise ("scripted output that returned before the `Sync` was sent is covered", `crates/jetty-server/tests/common/mod.rs`) and `scripted_output_then_sync_covers_its_events` (`tests/harness.rs`) stay true; a `Sync` is rare, so a flood is not undone by it. | Narrow the test client's promise and rewrite the tests that rely on it. |
| The tray | Gets every Overview. | **The same 16 ms as windows.** #131's tray threshold (one menu re-send per 100 ms) is #131's own measurement and stays there. | A per-connection interval: the Overview is built once and sent to all; a slower tray would need its own pending mark and flush. Worth it only if #131's measurement asks. |
| Needs-you count | Published when the Overview's stale mark was set in the turn. | **Published when either mark (immediate or paced) was set**, so a paced Overview does not delay the count. It is deduped by value, so it costs nothing extra. | Tie it to the paced mark: the count lags its status by up to 16 ms. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh view-pacing`. Never commit on `main`. TDD: every new check is
  shown failing once before it is trusted. The gate is `scripts/check.sh`; report counts ("Passed: N, Failed: 0").
- Touch only `crates/jetty-server` (and its tests). **No wire change, no `jetty-ui` change.** If a task finds it needs
  either, stop and ask the owner.
- Time comes in as `now` (`self.now.at`, read once per turn by `Router::run`); `ViewPace` reads no clock. Router unit
  tests use `RouterHarness` (`crates/jetty-server/src/router/test_support.rs`) and its fake clock (`RouterHarness::at`);
  the harness does not call `next_wake`, so a test ticks to the deadline itself. No sleep as synchronisation.
- Conventional Commits scoped by crate (`feat(jetty-server): …`, `test(jetty-server): …`); stage by path. `Refs #467`;
  `Fixes #467` on Task 3's commit.
- Keep a ledger of rulings (deviation, reason, cost if wrong); at the end write it into this file as
  "## Ledger of rulings" and report it.
- No behaviour change beyond the decisions table. Standards: no `unwrap`/`expect` outside tests except documented
  invariants; nothing blocks the router; ADR-0006 vocabulary.
- The closing task (Task 4): rebase onto `main`, `scripts/check.sh` green with counts, then the session lands itself
  with `scripts/land.sh`, closes #467 with the landed sha, and removes its worktree and branch.

## Review Focus

1. **The last title of a flood.** After the flood stops, the window and the Overview show the final title, within one
   interval, with no further event to wake the router. *Task 2 and Task 3 pin it with a test that ends a burst and
   ticks to `next_wake`.*
2. **A command during a pending interval.** A tab switch or a split while a view is pending sends one immediate view
   with the latest titles, and the pending mark is gone (no stale duplicate at the deadline). *Task 2.*
3. **A window that leaves while pending.** It detaches, closes, overflows or changes workspace before the flush: the
   flush skips it and never panics. *Task 2.*
4. **Status still reaches the tray before its Overview.** A notification is never held; only the Overview waits
   (`Outbox` writes notifications first, and the tray relies on it: `a_slow_tray_gets_the_notification_before_the_overview_it_caused`
   in `tests/overview.rs`). *Task 3 runs that test unchanged.*
5. **An idle router with a pending flush.** The last terminal exits while an Overview flush is pending for a tray or
   an empty window: `Router::next`'s idle shortcut must not strand it. *Task 3.*

---

### Task 1: `ViewPace`, the rule with time as an argument

**Files:**
- Create: `crates/jetty-server/src/router/view_pace.rs` (and its `#[cfg(test)] mod tests` file per standards §3)
- Modify: `crates/jetty-server/src/intervals.rs` (field `view_pace`, its default, the defaults test)
- Modify: `crates/jetty-server/src/router.rs` (module declaration only)

**Interfaces:**
- Produces: `pub(crate) struct ViewPace<K: Copy + Eq + Hash>` with
  `fn new(interval: Duration) -> Self`,
  `fn offer(&mut self, key: K, now: Instant) -> Offer` where `enum Offer { SendNow, Pending }`,
  `fn sent(&mut self, key: K, now: Instant)` (an immediate send of any cause: clears `key`'s pending mark and starts
  its interval),
  `fn is_pending(&self, key: K) -> bool`,
  `fn deadline(&self) -> Option<Instant>` (the earliest pending key's interval end),
  `fn due(&mut self, now: Instant, out: &mut Vec<K>)` (moves every key whose interval ended at or before `now` into
  `out` and clears it; reuses `out`'s storage),
  `fn take_all(&mut self, out: &mut Vec<K>)` (every pending key, for `Sync`),
  `fn forget(&mut self, key: K)` (a window that left).
- Produces: `Intervals::view_pace: Duration`, default `Duration::from_millis(16)`.

- [ ] **Step 1: Write the failing tests** in the module's tests file, with `Instant` values built from one base
  (no clock):
  - `the_first_offer_after_a_quiet_interval_sends_now`: `offer(k, t0) == SendNow`; `deadline() == None`.
  - `offers_inside_the_interval_wait_for_its_end`: after `offer(k, t0)` (SendNow), `offer(k, t0 + 1ms)` and
    `offer(k, t0 + 15ms)` are `Pending`; `deadline() == Some(t0 + 16ms)`; `due(t0 + 15ms)` yields nothing;
    `due(t0 + 16ms)` yields `[k]` once, and a second `due` yields nothing.
  - `a_flushed_key_starts_a_new_interval`: after the flush at `t0 + 16ms`, `offer(k, t0 + 17ms)` is `Pending` with
    deadline `t0 + 32ms` (the flush was a send).
  - `an_immediate_send_clears_the_pending_mark`: `offer` → `Pending`, then `sent(k, t)`: `is_pending(k)` is false,
    `deadline()` is `None`, `due` at the old deadline yields nothing.
  - `keys_are_paced_apart`: two keys offered at different times each get their own deadline; `deadline()` is the
    earlier; `due` between the two yields only the first.
  - `take_all_returns_every_pending_key`, `forget_drops_a_pending_key`.
  - `a_clock_that_does_not_advance_sends_once`: 1,000 offers at one `t0`: one `SendNow`, the rest `Pending`, one key
    due at `t0 + 16ms`.
  - In `intervals.rs`'s defaults test: `view_pace == Duration::from_millis(16)`.
- [ ] **Step 2:** `cargo test -p jetty-server view_pace` and the defaults test: they fail (no type, no field).
- [ ] **Step 3:** Implement. A small map from key to `{ last_send: Instant, pending: bool }` is enough; `deadline()`
  may scan (a router has a handful of windows). Document the rule in the module doc in one paragraph.
- [ ] **Step 4:** The tests pass; `cargo clippy -p jetty-server --all-targets -- -D warnings`.
- [ ] **Step 5:** Commit `feat(jetty-server): a pacing rule for views caused by terminal output` (Refs #467).

### Task 2: Workspace views caused by output are paced

**Files:**
- Modify: `crates/jetty-server/src/router/commands.rs` (`term_events`), `crates/jetty-server/src/router/status.rs`
  (`status_changed`), `crates/jetty-server/src/router.rs` (`refresh`, `turn`, the `Router` fields),
  `crates/jetty-server/src/router/windows.rs` (`next_wake`), `crates/jetty-server/src/router/queries.rs` (`sync`), and
  wherever a window detaches or changes workspace (find them: every caller that removes a connection or calls
  `set_workspace`/equivalent).
- Test: router unit tests beside `crates/jetty-server/src/router/test_support/tests.rs`.

**Interfaces:**
- Consumes: Task 1's `ViewPace<WindowId>`, `Intervals::view_pace`.
- Produces: `Router::refresh_from_output(&mut self, ws: WorkspaceId)`: for each window showing `ws`, `offer` its key;
  `SendNow` → the window's view now (as `refresh` does today for that window), `Pending` → nothing else.
  `status_changed` takes where its change came from (output or not) and calls `refresh_from_output` for output.
  `refresh` (any cause) calls `sent` for every window it sent a view to. `Router::flush_views(&mut self)` (the turn's
  flush step, after the timers, before the Overview publish) refreshes each due window's workspace; `Router::sync`
  flushes every pending window first.

- [ ] **Step 1: Write the failing tests** (start from the state `the_harness_delivers_what_terminals_send` and
  `two_tabs()` build: an attached window, a focused terminal; feed titles with `h.terminal(t).output(b"\x1b]2;…\x07")`):
  - `a_title_burst_sends_one_view_now_and_the_last_at_the_interval_end`: titles `a`, `b`, `c` in three turns at
    `at(1)`, `at(2)`, `at(3)`: `h.sent(1)` after `at(1)` holds one `Workspace` with title `a`; after `at(3)` none more;
    `h.tick(at(1 + 16))` sends exactly one `Workspace`, title `c`.
  - `a_single_title_change_still_goes_at_once`: unchanged timing of `the_harness_delivers_what_terminals_send` (keep
    that test as it is; it must pass unedited).
  - `a_command_during_a_pending_view_sends_one_view_with_the_latest_titles`: after a pending title, a client
    message that refreshes (e.g. selecting the other tab) at `at(5)` sends one `Workspace` with the latest title, and
    `h.tick(at(17))` sends none.
  - `a_window_that_leaves_while_pending_is_skipped`: pending title, then the window detaches; the tick at the deadline
    sends nothing and does not panic. Adversarial variants in the same test or beside it: the window switches
    workspace while pending; the terminal exits while pending.
  - `sync_flushes_a_pending_view_before_its_answer`: pending title, then `ClientMsg::Sync { id }`: `h.sent(1)` holds
    the `Workspace` with the latest title before `Synced { id }`.
  - `a_pending_window_reads_no_folder_per_event`: a terminal whose tab title comes from its folder (no OSC 7, scripted
    `set_cwd`), a burst of status reports while pending: the scripted `TerminalIo` counts `cwd` calls (add a counter to
    `jetty-pty`'s scripted terminal only if it has none — check first); the burst makes no call after the first.
  - Keep green unedited: `title_spam_from_an_unfocused_terminal_sends_no_views` (`tests/session.rs`),
    `scripted_output_then_sync_covers_its_events` (`tests/harness.rs`), `title_and_cwd_propagate`
    (`tests/session.rs`).
- [ ] **Step 2:** Run them: the burst and leave tests fail (one view per turn today); the others pass or fail as named.
- [ ] **Step 3:** Implement. In `term_events`, while the window is pending skip `titles_changed` (its `/proc` reads)
  and only set the model; the flush rebuilds from the model. Add the earliest pending deadline to `next_wake`.
- [ ] **Step 4:** `cargo test -p jetty-server`; fmt; clippy.
- [ ] **Step 5:** Commit `feat(jetty-server): workspace views caused by terminal output are paced` (Refs #467).

### Task 3: Overviews caused by output are paced

**Files:**
- Modify: `crates/jetty-server/src/router/overview.rs` (a second, paced mark), `router/overview_actions.rs`
  (`publish_overview`), `router.rs` (`turn`'s publish step and `publish_needs_you`'s trigger, `next`'s idle shortcut),
  `router/commands.rs` and `router/status.rs` (output-caused marks), `router/queries.rs` (`sync`).
- Test: router unit tests; `crates/jetty-server/tests/flood_echo.rs` (measure only, no assertion added).

**Interfaces:**
- Consumes: Task 1's `ViewPace` (a second instance keyed by `()`, or a dedicated field in `Overview`), Task 2's
  `status_changed` cause.
- Produces: `Overview::mark_stale_from_output(&mut self)`; `publish_overview` publishes when the immediate mark is
  set, or when the paced mark is set and the pace allows (`SendNow` or due); an immediate publish counts as `sent`.

- [ ] **Step 1: Write the failing tests** (an empty window or a subscribed window; `h.sent(w)` collects Overviews):
  - `a_title_burst_publishes_one_overview_now_and_the_last_at_the_interval_end`: as Task 2's burst test, counting
    `ServerMsg::Overview`; the final one shows title `c`.
  - `a_client_change_publishes_the_overview_at_once`: a rename or attention change during a pending Overview
    publishes immediately with the latest titles; no extra one at the deadline.
  - `the_needs_you_count_is_not_paced`: a status change from output that changes the count publishes `NeedsYou` in
    the same turn even while the Overview is pending.
  - `a_pending_overview_survives_the_last_terminal_exiting`: tray attached, pending Overview, the last terminal exits:
    the next `next_wake` (or the idle shortcut) still delivers the flush. Make `Router::next`'s idle test consult the
    pending deadline, as it consults `layouts.deadline()`.
  - `sync_flushes_a_pending_overview_before_its_answer`.
  - Keep green unedited: `a_slow_tray_gets_the_notification_before_the_overview_it_caused`,
    `an_overflowing_tray_reaches_the_helper` (`tests/overview.rs`).
- [ ] **Step 2:** They fail as expected.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** `cargo test -p jetty-server`; fmt; clippy. Then measure: `cargo test --release -p jetty-server --test
  flood_echo -- --ignored --nocapture`, three runs at the base commit (`git stash` is forbidden: use
  `git worktree add` of the base sha in a temporary folder, or check out the base in this worktree before the change
  commit) and three at the change. Record the title phase's views, Overviews and process CPU beside the bell phase's,
  with the load average. Expected after: about one view and one Overview per 16 ms of the phase (≈ 125 to 130 per
  2 s), CPU near the bell phase. This is a measurement, not a gate; numbers go in the commit body.
- [ ] **Step 5:** Commit `feat(jetty-server): Overviews caused by terminal output are paced` with `Fixes #467` and the
  numbers.

### Task 4: Closing

- [ ] Rebase onto `main` (look for other plans that touched `crates/jetty-server/src/router`); rebuild;
  `scripts/check.sh` with counts.
- [ ] Write "## Ledger of rulings" into this file; commit `docs(plans): the view pacing plan's ledger of rulings`.
- [ ] `scripts/land.sh`; then `gh issue close 467 --comment "landed in <sha>"` with the before/after numbers, a
  comment on #131 (the tray now gets at most about 60 Overviews a second in a flood; its 100 ms threshold is still
  #131's), remove the worktree and branch, and report the ledger.

## Ledger of rulings

Rulings the executing session made where the plan was silent or contradicted itself (deviation, reason, cost if wrong).

1. **Only `term_events` is an output cause.** Agent hooks (`router/agents.rs`) and status timers and the busy poll
   (`router/status.rs`) keep immediate views. Reason: the decisions table treats the poll and timers as immediate;
   agent hooks are client messages. Cost if wrong: an agent-hook status flood is unpaced (bounded by the hook rate).
2. **An immediate send clears a pending mark, and starts the interval, only when the key is pending.** Deviation:
   the plan said `refresh` (any cause) calls `sent`. Reason: the plan's own tests contradict that rule. With it, the
   attach view at `at(0)` starts the interval, so the title at `at(1)` would wait, and both
   `the_harness_delivers_what_terminals_send` (unedited) and the burst test fail; three tests failed under the
   literal rule. The same rule applies to the Overview. Cost if wrong: an output view or Overview may follow a
   command's by less than 16 ms (at most one extra per client message).
3. **Shell marks are output-caused.** `on_command_event` applies the mark's status and returns whether it changed.
   `term_events` adds that to its turn's single `status_changed(.., Output)`. Prompt side effects (the context
   refresh, re-run readiness) stay immediate. Found by the Task 2 review: marks went through `status_input`'s
   immediate path, bypassing pacing and reading `/proc` for a pending window. Cost if wrong: none observed. A mark's
   view now goes after the turn's batch, as reports and bells already did.
4. **A `refresh` reached through output sets the paced Overview mark** (`refresh_by(ws, ViewCause::Output)` from
   `refresh_from_output`, `flush_views` and `flush_all_views`). Without it, every paced view would publish an
   immediate Overview. Cost if wrong: a few lines in `refresh_by`.
5. **The paced Overview state is a `ViewPace<()>` inside `Overview`** (kept pure), not a `Router` field.
6. **Review Focus 5's test premise is false.** A terminal exit goes through `apply`, whose immediate mark publishes
   a pending Overview at once, so nothing can be stranded. `the_last_terminal_exiting_publishes_the_overview_at_once`
   pins that, and `a_pending_overview_keeps_the_router_from_idling` pins the defensive `idle()` guard. Cost if wrong:
   the strand path is guarded but only white-box tested.
7. **The measurement baseline is `b7b2837a`** (main before the plan), built in a scratch `git worktree add
   --detach` with its own target directory. The numbers are for the whole plan, not Task 3 alone.
8. **The gate's one failure is the known flake #473.** `app::overview_tests::the_gap_above_a_card_takes_no_pointer`
   (`jetty-ui`) failed once under load average 16–23, then passed 5 of 5 alone; this plan changes no `jetty-ui`
   code. Cost if wrong: a real `jetty-ui` regression from `main` would also reproduce on `main`.

Measured (`flood_echo`, release, 3 runs each, ~2.05 s phases, load average 16–23):

| | title views | title Overviews | title CPU | bell CPU |
|---|---|---|---|---|
| `b7b2837a` | 15,862–20,395 | 15,762–20,330 | 4.03–4.86 s | 1.49–1.58 s |
| after | 131–132 | 131–132 | 2.03–2.08 s | 1.45–1.53 s |

The title phase still costs about 0.55 s of CPU above the bell phase (a follow-up for the owner to decide).
