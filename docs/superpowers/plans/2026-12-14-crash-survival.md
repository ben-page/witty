# Crash Survival Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Owner flags:** none. No decision here changes the keeper protocol (`jetty-protocol/src/keeper.rs`) or `apps/keeper`;
no keeper message is added. Every decision below is the plan's, with its cost in the table.

**Goal:** Programs survive a server crash in the cases the keeper exists for: a panic that escapes containment (#427),
a terminal opened just before a panic or `SIGKILL` (#428), an orphan the keeper hands over late (#438), a tab made just
before a crash (#444), a held command whose shell is taken over (#576), a restore that panics and a keeper that stops
reading (#431, two items).

**Architecture:**
- jetty-core: an adopted leaf keeps a command still held; a restore can leave every saved terminal id free for late
  orphans; a late orphan joins "Recovered".
- jetty-server: creating a terminal or taking a held command saves the layouts at once. A panic anywhere on the router
  thread is caught with the router still owned, so its terminals are left to a keeping keeper and nothing is dropped.
  A panicking restore recovers every orphan. A late orphan reaches the router as a message and is taken over.
- apps/server: the keeper link sends on the caller's thread when nothing is queued (non-blocking), so a `Register`
  reaches the kernel before the terminal is shown. Its backlog is bounded, and it is written out before a panic exit.

**Tech Stack:** Rust 1.100, edition 2024; `crossbeam-channel`, `rustix` (`SendFlags::DONTWAIT`, already a
dependency of jetty-platform). No new dependency.

**Spec:** the issues, paraphrased:
- #427: a panic escaping containment reaches `Err(_)` in `spawn_router` (`jetty-server/src/run.rs:155-163`) after
  unwinding drops `Router`, whose `TerminalHandle`s kill every program (`jetty-pty/src/io.rs:487`). `keeps()` and
  `leave_to_keeper()` in `after_panic` are uncontained (`router/panics.rs:303-304`). Wanted: no escaped panic ends a
  program the keeper keeps; a test proves it.
- #428: on the panic exit `run_server` skips the link (`apps/server/src/main.rs:371-378`), so a queued `Register` is
  lost. `SIGKILL` has the same race: register before the terminal is shown, or document the window.
- #438: an orphan arriving after `ORPHANS_WAIT` is closed (`apps/server/src/keeper/take.rs:62-84`). Wanted: taken over
  into "Recovered" through the running router; a test sends one after the wait.
- #444: layouts save at most once a second (`layout_saver.rs:40-45`). Wanted: creating a terminal saves at once; a
  test crashes right after a new tab and finds it in its place.
- #576: `adopt_terminal` (`jetty-core/src/lifecycle/restore.rs:290-304`) drops the held command. Pinned by
  `a_held_command_after_a_second_crash` (`jetty-server/tests/takeover.rs:269-307`) asserting `None`; flip it.
- #431, item 1: a restore panic closes every orphan (`router/restore.rs:41-47`). Item 9: the link's queue is
  `unbounded()` (`apps/server/src/keeper.rs:254`).

**Already done (close or trim at landing):** none. Each item above was checked live at aba7ddb1 at the cited lines.

**Binding:** `docs/engineering/standards.md` §1.3, §2, §3; ADR-0034, ADR-0037.

## Owner decisions taken by this plan

| Decision | Today | This plan's choice, and why | Cost of choosing otherwise |
|---|---|---|---|
| #428 `SIGKILL`: register before shown, or document | `register` queues; the writer thread sends later. | When nothing is queued or in flight, `register`/`close` send at once, non-blocking, on the caller's thread. The `Register` is in the keeper's socket before the view is built. Fds in flight survive the sender's death, so a later `SIGKILL` loses nothing. The send falls back to the queue on `EAGAIN` or a backlog. Only that backlogged case keeps the window; the module doc says so. No protocol change. | Document only: a `SIGKILL` can still take the newest terminal. Round trip (`List`→`Held`) before showing: every new tab waits on the keeper, the router needs a pending state, and `Held` grows with the table. |
| #431 bound on the link's backlog | Unbounded; holds 2 fds per `Register`. | `QUEUE_CAP = 1024` messages. Past it the link counts as lost, as after a failed send: reported once, connection shut down, later calls do nothing. | Dropping one message: a lost `Close` leaves a program that never gets its hangup. Blocking: forbidden on the router thread. |
| #438: where a late orphan goes, and its id | A fresh shell restored in its place keeps the orphan's saved id; the orphan is closed. | `TerminalKeeper::take_orphans` says whether the list is whole. If it is not, the restore gives fresh shells new ids (`Model::restore_reserving`), so every saved id stays free. A late orphan joins the unrenamed "Recovered" workspace, else a new one first in the detached list. | Without reserving, the commonest late orphan collides with its own fresh shell and is still closed. |
| #438: late orphan edge rules | Closed. | Exit under way: closed. Upgrade running: copies dropped, keeper keeps it (the upgrade's take hands it on). Same id and pid as a held terminal: copies dropped. Id held by another program, or refused by the model: closed, `warn`. | Closing during an upgrade kills a program; keeping a colliding one leaves it running unseen (ADR-0037). |
| #576: which command an adopted terminal holds | None. | Only `SavedTerminal::held`, the one still held and not yet run or dismissed. Taking a held command (run or dismiss) saves at once. | Re-offering `command`, `running` or the agent's resume offers to rerun a program that still runs. |
| #444: what saves at once | Nothing; every change waits up to 1 s. | A terminal started or taken over, and a held command taken. Every other change keeps the 1 s debounce. | Saving on every change: resize and ratio drags write the file many times a second. |
| #427: escaped panic | Unwinds, drops the router, kills all. | Caught on the router thread with the router owned. Handled as a turn's unblamed panic (handed over → `HandedOver`, incoming → abort, else `after_panic(None)`). A `LeftToKeeper` end forgets the whole router, as `HandedOver` does. If `keeps()` panics, the keeper counts as keeping: the process exits next and closes its copies either way. | Forgetting only on `Err(_)` in `run.rs`: too late, the unwind already dropped the handles. |
| #431 restore panic | Saves an empty layout, closes every orphan. | Rebuild the model: `Model::new(recently_closed)` with a fresh name seed. Restore an empty layout with the orphans, so all go to "Recovered". The empty-layout save stays. Only if that also panics are they closed, as today. | Reusing the half-changed model: its invariants may be broken, so a second restore can panic again. |
| #428 panic-exit drain | None. | `KeeperLink::flush(FLUSH_WAIT = 1 s)`: waits until the backlog is written (fds in the kernel suffice), not handled. | `finish` (a `List` round trip) waits for more than needed and marks the link ending. |

## Global Constraints

- Execute in its own worktree: `scripts/new-worktree.sh crash-survival` (`~/Solutions/jetty-crash-survival`, branch
  `plan/crash-survival`). Never commit on `main`.
- TDD. The gate is `scripts/check.sh`, green before every commit, with counts ("Passed: N, Failed: 0").
- Show every new test failing once against the break its step names, then revert the break.
- Conventional Commits scoped by crate (`jetty-core`, `jetty-server`, `jetty-platform`, `apps/server`), staged by path,
  each carrying `Refs #N` for the issues it touches.
- No `unwrap`/`expect` outside tests. No sleep as synchronisation in tests (the existing bounded `poll_until` and
  `recv_timeout(LIVENESS)` are the waits). Nothing new blocks the router thread: the direct send is non-blocking.
- Not touched (K2's): `crates/jetty-protocol/src/keeper.rs`, `apps/keeper/`.
- Shared files, edited append-only: `crates/jetty-server/src/lib.rs` (one re-export),
  `crates/jetty-server/src/router/test_support.rs`, `crates/jetty-platform/src/lib.rs` (one re-export).
- `router/panics.rs`: only `after_panic` and one `blamed` arm change. context-host adds `jetty_core::panic_text` but
  leaves this file's copy alone; switching to it is not this plan's work.
- **Untouched:** `git diff main...HEAD -- scripts crates/jetty-config crates/jetty-vt crates/jetty-term
  crates/jetty-context crates/jetty-ui crates/jetty-render crates/jetty-tray crates/jetty-dbus tools
  crates/jetty-core/src/status.rs crates/jetty-core/src/notify.rs crates/jetty-server/src/router/status.rs
  crates/jetty-server/src/router/status crates/jetty-server/src/damage crates/jetty-server/src/helper.rs
  crates/jetty-platform/src/wayland apps/server/src/tray_helper.rs apps/server/src/hook crates/jetty-protocol apps/keeper
  docs/engineering docs/user docs/superpowers/specs docs/adr/0058-the-chromes-colours-are-perceptual-roles.md` prints
  nothing at every task.
- Keep a ledger of rulings (deviation, reason, cost if wrong); write it into this file as "## Ledger of rulings" at
  the end.

## Review Focus

1. **Order to the keeper.** Direct sends must never overtake a queued or in-flight message. Otherwise a `Close(X)`
   could reach the keeper before `Register(X)`, and the keeper would keep a dead terminal's master. Task 8's ordering
   test pins it.
2. **Nothing dropped after `LeftToKeeper`.** Whichever way the router ends with the keeper keeping, no `TerminalHandle`
   drops: a drop kills its program. Task 6's tests count kills and `Close`s.
3. **A late orphan's id.** It can collide with a terminal this server started after the restore. That needs an id
   unsaved at the crash (rare after #444), a keeper answer over 2 s, and this server issuing the same id first. The
   orphan is then closed, and the module docs say so. Task 7b's collision test pins it.
4. **A restore whose `apply` panics** (not `Model::restore`) now escapes to Task 6's guard. It leaves the terminals to
   the keeper, which restarts the server, which may panic again. Task 0 checks the keeper's restart limit. With none,
   the closing task files an issue.
5. **A real `SIGKILL` end to end** (apps/server, a real keeper) is NOT MEASURED here. Task 8 pins the kernel fact (a
   packet survives its sender's close) and the direct send. The rest is the existing `a_killed_server_is_replaced...`.

---

## Task 0: Pre-flight

- [ ] Create the worktree. Run `scripts/check.sh`; stop if not green. Record its counts in the ledger.
- [ ] `git log --oneline aba7ddb1..main -- crates/jetty-server crates/jetty-core/src/lifecycle crates/jetty-core/src/saved.rs apps/server crates/jetty-platform/src/unix/fdpass.rs`.
      Read each diff and adjust tasks with a ruling.
- [ ] Re-locate every file:line in **Spec**, the decision table and the tasks. Run `grep -n` for: `fn spawn_router`,
      `fn after_panic`, `fn leave_to_keeper`, `fn take_orphans`, `fn restore_layouts`, `fn adopt_terminal`,
      `fn recover`, `fn changed`, `unbounded()`, `Late::Close`, `TerminalsLeftToKeeper`, `fn send_with_fds`. Record them.
- [ ] Confirm `rustix::net::SendFlags::DONTWAIT` exists at the pinned version (`cargo doc -p rustix --no-deps` or
      the registry source). Confirm `apply_settings` sets nothing on `self.model`
      (`grep -n 'model' crates/jetty-server/src/router/live_settings.rs`): Task 5 rebuilds the model.
- [ ] Find whether the keeper stops restarting a server that keeps crashing:
      `grep -rn -i 'restart' apps/keeper/src/*.rs`. Record the answer for Review Focus 4.

## Task 1: Test files split before they grow (pure moves)

- **Files:**
  - `crates/jetty-server/tests/takeover.rs` → `tests/takeover/main.rs` plus `tests/takeover/support.rs`: the
    `OrphanKeeper` fake, `orphans`, `null`, `saved`, `layout`, `start`, `calls`, `held_of`.
  - `crates/jetty-core/src/lifecycle/restore/tests.rs` (672 lines) → keep up to `end_for_restart...`. Move
    `adopted_leaf` through the end (the adoption and id tests) to `restore/tests/adopt.rs`.
  - `apps/server/src/keeper/tests.rs` (600 lines) → move the take tests (`take_orphans_*`, `an_orphan_that_comes_*`,
    `take_terminals_*`, `take_over_*`) to `keeper/tests/take.rs`; shared fixtures stay in `tests.rs`, `pub(super)`.
- **Requirement:** names and assertions unchanged; only `mod`/`use` lines change. Count per crate before and after:
  `cargo test -p jetty-server --test takeover`, `cargo test -p jetty-core --lib lifecycle::restore`,
  `cargo test -p jetty-server-app --lib keeper` (check the package name in `apps/server/Cargo.toml`). Equal counts.
- [ ] Move, count, untouched check, `scripts/check.sh`. Three commits, `refactor(<crate>): ... tests load from their
      own files` (`Refs #427`).

## Task 2: An adopted leaf keeps a command still held (jetty-core, #576)

- **Files:** `crates/jetty-core/src/saved.rs`, `crates/jetty-core/src/lifecycle/restore.rs`,
  `restore/tests/adopt.rs`.
- **Interfaces:** `SavedTerminal::still_held(&self) -> Option<String>`: `held` if it is usable command text (the same
  `usable` check `held_command` applies), else `None`. `adopt_terminal` sets `info.held = t.still_held()`.
  `recover`'s leafless adoptions hold nothing.
- **Tests (`adopt.rs`):** state from `an_adopted_leaf_keeps_its_id_and_holds_nothing`'s layout.
  - `an_adopted_leaf_keeps_a_command_still_held`: leaf 5 with `held: Some("htop")` → `terminal(5).held == "htop"`.
  - Adversarial:
    - a leaf with `command: ["htop"]` only → `None`;
    - `running: Some("make")` only → `None`;
    - an agent with a session and a resume that answers → `None`;
    - `held: Some("rm\u{1b}[2J")` → `None`;
    - an adopted id no leaf names (Recovered) → `None`.
  - The existing `an_adopted_leaf_keeps_its_id_and_holds_nothing` keeps passing (its leaf has no `held`).
  - Break: `adopt_terminal` ignores `still_held`.
- [ ] Test fails to compile, implement, show the break, `scripts/check.sh`. Commit
      `fix(jetty-core): a terminal taken over keeps the command still held for it` (`Refs #576`).

## Task 3: A restore can leave saved ids free for late orphans; a late orphan is recovered (jetty-core, #438)

- **Files:** `crates/jetty-core/src/lifecycle/restore.rs`, `restore/tests/adopt.rs`.
- **Interfaces:**
  - `pub fn restore_reserving(&mut self, saved, adopted, resume, now_unix) -> Vec<Effect>`: as `restore`, but no fresh
    shell keeps its saved terminal id. Workspace and tab ids are kept as before. `restore` is unchanged and shares
    the body through a flag on `Restoring`.
  - `pub fn recover_late(&mut self, id: TerminalId, now_unix: UnixSeconds) -> Vec<Effect>`: empty when `id` is not
    issuable or is live. Otherwise it takes `id` over in a new tab of the workspace named "Recovered" that is not
    `renamed`; with none, it creates one, first in the detached list. It returns `AdoptTerminal { id }` and that
    workspace's `WorkspaceChanged`, and skips the id counter past `id`.
- **Tests:**
  - `a_reserving_restore_gives_fresh_shells_new_ids`: the layout of `restore_keeps_saved_workspace_tab_and_terminal_ids`
    → the workspace and tab ids are kept; the terminal ids are not, and all differ from the saved ones.
  - `a_late_orphan_joins_recovered`. State: a reserving restore with adopted `[9]`, which makes "Recovered"; then
    `recover_late(5)`. Expect one Recovered with tabs `[9]`, `[5]` and effects `AdoptTerminal{5}` and
    `WorkspaceChanged`. Then `recover_late(7)` after the user renamed it (`rename_workspace`) → a second workspace,
    first in the detached list.
  - Adversarial:
    - `recover_late` of a live id → empty, model unchanged;
    - of 0 and of `ID_LIMIT` → empty;
    - the next id issued after `recover_late(900)` is past 900.
  - Break: drop the reserving flag check (the fresh shells keep their ids).
- [ ] Red, implement, break, `scripts/check.sh`. Commit `feat(jetty-core): late orphans can be taken over into Recovered`
      (`Refs #438`).

## Task 4: Creating a terminal or taking a held command saves at once (jetty-server, #444, #576)

- **Files:** `crates/jetty-server/src/layout_saver.rs`, `router.rs` (`apply`'s `SpawnTerminal`/`AdoptTerminal` `Ok`
  arms), `router/restore.rs` (`answer_held`, after a `Some` from `take_held`), `router/restore/tests.rs`,
  `tests/takeover/main.rs`, `support.rs`; ADR-0034.
- **Interfaces:** `LayoutSaver::changed_now(&mut self, now: Instant)`: unless frozen, the save is due at `now`, even if
  a later deadline was pending. The turn's `save_layouts_if_due` (`serve.rs:171`) then writes it in the same turn.
- **Tests:**
  - `layout_saver.rs`: `a_terminal_created_is_saved_at_once`:
    - `changed(t0)`, then `changed_now(t0)` → `due(t0, ..)` is `Some`;
    - adversarial: after `freeze`, `hold` or `abandon`, `changed_now` saves nothing;
    - two `changed_now` in one turn → one save;
    - a title-only difference is still skipped.
  - `router/restore/tests.rs`: `a_new_tab_is_saved_in_the_turn_that_made_it`.
    - State: `RouterHarness` with a `LayoutStore` that sends each save on a channel (in this test file).
    - `attach`, then `from(1, NewTab, at(0))`.
    - The store receives (`recv_timeout(LIVENESS)`) a layout naming the new terminal, while the clock is never moved
      past `at(0)`.
    - Adversarial: `SetRatio` at `at(0)` → `h.r.layouts.deadline() == Some(at(0) + SAVE_DELAY)`.
    - Break: remove `changed_now` from `apply`.
  - `tests/takeover`, `a_tab_made_just_before_a_crash_is_taken_over_in_its_place`.
    - First server: `OrphanKeeper` (keeps), a store in `state`, and a spawner wrapper in `support.rs` that panics on
      its next spawn once armed.
    - Attach, `NewTab` → terminal N. Arm the wrapper. A second `NewTab` makes the router panic, blamed on no
      terminal. The server ends `Err(TerminalsLeftToKeeper)` (`wait_result`) and saves nothing more.
    - Second server: orphans = the first server's ids.
    - N is in the saved workspace's tabs, not in a "Recovered" workspace.
    - Break: remove `changed_now`; the crash comes within the debounce, and N lands in Recovered.
  - `a_held_command_after_a_second_crash`, flipped:
    - after the first restore, `poll_until` the store's layout gives 6 `held == Some("htop")`;
    - take that layout as the crash left it;
    - the second server: `held_of(&ws, 6) == Some("htop")`;
    - adversarial: `held_of(&ws, 5) == None`; 5 was adopted the first time and its leaf carries only `command`.
    - Update its doc comment. Break: Task 2's.
- [ ] Revise ADR-0034 "When it is saved" per `docs/rules/process/docs-and-rules.md` (`; revised <date> (#444)`,
      `## Revisions` entry quoting the old sentence). Update `layout_saver.rs`'s module doc.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commits:
      - `feat(jetty-server): creating a terminal saves the layouts at once` (`Refs #444`);
      - `test(jetty-server): a held command survives a second crash` (`Refs #576`).

## Task 5: A restore that panics recovers every orphan (jetty-server, #431)

- **Files:** `router/restore.rs` (`restore_layouts`), `router/restore/tests.rs`, `test_support.rs` (append
  `orphan_keeper(cfg, ids) -> KeeperCalls`: a recording keeping keeper whose `take_orphans` hands `/dev/null` orphans).
- **Requirement:** when `model.restore` panics:
  - the saved layouts are cleared as today;
  - the model is rebuilt from its Recently closed list. That read is contained; on a panic, start from an empty
    list;
  - a contained `restore(SavedLayout::default(), &adopted, ..)` is applied;
  - then `close_orphans_left` runs.
  
  The module and fn docs say every orphan goes to "Recovered".
- **Tests:** `a_restore_that_panics_recovers_every_orphan`.
  - State:
    - `cfg.agents` = a fake `AgentService` (in the test file) whose `resume_command` panics;
    - `cfg.layouts` = an agent leaf with a session, plus leaf 5;
    - `orphan_keeper(&mut cfg, &[5, 9])`;
    - `cfg.store` loads one Recently closed record.
  - Run `h.r.take_orphans(); h.r.restore_layouts()`.
  - Expect:
    - one workspace "Recovered" with tabs `[5]`, `[9]`, both held;
    - no `Close` for either;
    - Recently closed still has its record.
  - Adversarial: no orphans → no workspace, nothing closed.
  - Break: the old `close_orphans_left` path.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `fix(jetty-server): a restore that panics recovers the orphans instead of closing them` (`Refs #431`).

## Task 6: A panic that escapes containment leaves the terminals to the keeper (jetty-server, #427)

- **Files:**
  - Create `router/escape.rs` and `router/escape/tests.rs`.
  - Modify `router.rs` (`run`, `run_takeover`, `mod escape;`), `router/serve.rs`, `router/panics.rs` (`after_panic`),
    `run.rs` (docs, one test), `test_support.rs` (append `RouterHarness::into_router(self) -> Router`).
- **Interfaces:**
  - `serve(mut self)` splits:
    - `serve_loop(&mut self) -> RouterEnd`: the loop, unchanged;
    - `conclude(self, end: RouterEnd) -> RouterEnd`: today's post-loop code. A `LeftToKeeper` end runs
      `persist.finish` (contained), then `mem::forget(self)`, as `HandedOver` does.
  - `escape.rs`:
    - `fn run_guarded(mut self, body: impl FnOnce(&mut Router) -> RouterEnd) -> RouterEnd`: catches a panic in
      `body` with `self` owned, then `conclude`s.
    - `fn after_escape(&mut self, panic: &(dyn Any + Send)) -> RouterEnd`: what `serve`'s `Err` arms do, never
      unwinding. Every call into router state is `contained`.
    - `run` and `run_takeover` put their whole bodies in `run_guarded`.
  - `after_panic`: `keeps()` and `leave_to_keeper()` each `contained`; a panic in `keeps()` counts as keeping.
    `left_to_keeper` is set before the leave.
- **Tests (`escape/tests.rs`):** state from `a_panic_with_a_keeping_keeper_leaves_every_terminal_to_it`
  (`panics.rs:783`): a keeping keeper, two tabs. Take each `h.terminal(t)` script, then `into_router`.
  - `a_panic_outside_a_turn_leaves_every_terminal_to_a_keeping_keeper`: `run_guarded(|_| panic!(..))` →
    `LeftToKeeper`; kills 0 per script; no `Close`.
  - `without_a_keeping_keeper_an_escaped_panic_ends_everything`: `recording_keeper` → `Panicked`; each killed once and
    closed once.
  - `a_panic_in_keeps_after_a_panic_still_leaves_the_terminals`: a keeper whose `keeps()` panics; `after_panic(None,
    ..)` returns `false`, kills 0.
  - `an_escaped_panic_while_taking_over_drops_nothing`: if `router/takeover/tests.rs` has a harness for an incoming
    takeover (`grep -n begin_incoming`), escape inside it → `Aborted`, kills 0. Otherwise record a ruling and keep
    the case in Review Focus.
  - `run.rs`: `an_escaped_panic_with_a_keeping_keeper_is_left_to_the_keeper`:
    `spawn_router(move || r.run_guarded(|_| panic!()))` → `Err(TerminalsLeftToKeeper)`.
  - Breaks: `run_guarded` re-raises the panic (`resume_unwind`), and the first test counts kills 2. Then
    `after_panic` calls `keeps()` uncontained.
  - The existing `exit.rs` test (`r.run(listening)` under `catch_unwind`, expects `Panicked`) still passes.
- [ ] Red, implement, breaks, `scripts/check.sh`. Commit
      `fix(jetty-server): a panic that escapes containment leaves the terminals to the keeper` (`Refs #427`).

## Task 7a: The orphan take says whether its list is whole (jetty-server + apps/server, #438)

- **Files:**
  - `crates/jetty-server/src/keeper.rs`, `lib.rs` (re-export);
  - `router/terminals.rs` (`take_orphans`), `router/restore.rs`, `router.rs` (field `orphans_whole: bool`, default
    `true`), `test_support.rs`;
  - `tests/{takeover/support.rs,keeper.rs,upgrade.rs,upgrade_new.rs}` (the signature only);
  - `apps/server/src/keeper.rs`, `keeper/take.rs`.
- **Interfaces:** `pub struct TakenOrphans { pub orphans: Vec<Orphan>, pub whole: bool }`;
  `TerminalKeeper::take_orphans(&self) -> TakenOrphans`. `NoKeeper` and the fakes: `whole: true`. `KeeperLink`:
  `whole` is `wait_for_orphans`'s `Ok`. `restore_layouts` calls `restore_reserving` when `!orphans_whole`.
- **Tests:**
  - `keeper/tests/take.rs`: `take_orphans_returns_what_came_by_its_wait` also asserts `!whole`; the full-list test
    asserts `whole`.
  - `tests/takeover`: `an_incomplete_orphan_list_leaves_saved_ids_free` — `OrphanKeeper` returns `[5]` with
    `whole: false` → 6's place holds a fresh shell whose id is not 6.
  - Break: always `restore`.
- [ ] Red, implement, break, `scripts/check.sh`. Commit
      `feat(jetty-server): an incomplete orphan list leaves the saved terminal ids free` (`Refs #438`).

## Task 7b: A late orphan is taken over through the running router (jetty-server + apps/server, #438)

- **Files:**
  - `crates/jetty-server/src/keeper.rs` (`KeeperEvents::late_orphan(&self, orphan: Orphan)`);
  - `router.rs` (`RouterMsg::LateOrphan(Orphan)` and its `handle` arm), `router/panics.rs` (`blamed`: blames nobody);
  - `router/restore.rs` (`fn late_orphan(&mut self, orphan: Orphan)`), `router/terminals.rs`, its tests;
  - `apps/server/src/keeper.rs` (`connect` takes `late: impl Fn(Orphan) + Send + Sync + 'static`; `link` passes
    `events.late_orphan`; module doc lines 9-11);
  - `keeper/take.rs` (`Late::Hand` replaces `Late::Close` after `take_orphans_by`; `take_terminals_by` keeps `Close`
    and `Drop`), `keeper/read.rs` (keeps the exit sender for a handed orphan too), `keeper/tests/take.rs`.
- **Requirement (`late_orphan`), in order:**
  1. An exit under way (`self.ending`) → closed in the keeper.
  2. An upgrade running (`takeover.is_active()`) → copies dropped, left with the keeper.
  3. The id is held here and the pid is `shell_pid()` → copies dropped (`warn`, handed over twice).
  4. The id is held by another program → closed (`warn`).
  5. Otherwise `recover_late`. Empty → closed. Else the orphan joins `Terminals`' orphans and the effects are applied
     (adoption, Task 4's at-once save).
- **Tests:**
  - `keeper/tests/take.rs`: `an_orphan_that_comes_after_the_take_is_handed_to_the_router`, replacing
    `..._is_closed`. The `late` callback gets orphan 9; the fake receives no `Close`; a following
    `Exited { terminal: 9, code: Some(4) }` reaches the orphan's `exit`. Adversarial: after an incomplete
    `take_terminals_by` a late orphan is still only dropped.
  - `tests/takeover`: `a_late_orphan_is_taken_over_into_recovered`. Grab `cfg.inbox.keeper_events()` in `start`'s
    tweak. Return `[5]`, `whole: false`, then send orphan 6 through `late_orphan`. Expect:
    - "Recovered" holds `[6]`;
    - `spawner.adopted() == [5, 6]`;
    - no `Close(6)`;
    - its output reaches a window attached to Recovered.
  - Adversarial (router unit, `router/restore/tests.rs`, `orphan_keeper`):
    - a late orphan with a held id and the same pid → no `Close`, the terminal is not killed;
    - with a different pid → one `Close`, the held terminal is not killed;
    - while `ending` → one `Close`;
    - while an upgrade is active, if a harness sets it (else a ruling) → no `Close`.
  - Break: `late_orphan` always closes.
- [ ] Red, implement, break, `scripts/check.sh`. Commits:
      - `feat(jetty-server): a late orphan is taken over into Recovered` (`Refs #438`);
      - `feat(apps/server): the keeper link hands late orphans to the router` (`Refs #438`).

## Task 8: The link sends at once when it can, and its backlog is bounded (jetty-platform + apps/server, #428, #431)

- **Files:** `crates/jetty-platform/src/unix/fdpass.rs` (+ in-file tests), `jetty-platform/src/lib.rs` (re-export);
  `apps/server/src/keeper.rs` (`Queue`, `write_loop`, module doc), `keeper/tests.rs`.
- **Interfaces:**
  - `pub fn try_send_with_fds(s: &SeqStream, bytes: &[u8], fds: &[BorrowedFd<'_>]) -> io::Result<bool>`: as
    `send_with_fds` with `DONTWAIT`; `Ok(false)` on `WouldBlock`.
  - `Queue` gains shared `Arc<Backlog>`: a `Mutex<usize>` (queued plus in flight), a `Condvar`, and the stream.
    - `send`: under the lock, if the count is 0, try the direct send. `Ok(true)` → done. `Ok(false)` → queue it. An
      error → the failed-send path.
    - Otherwise, if the count is `QUEUE_CAP` → report lost ("the keeper stopped reading") and shut the stream down.
      Else count + 1 and queue.
    - `write_loop` decrements and notifies after each send, never holding the lock while it sends.
    - `pub(super) fn backlog(&self) -> usize`. `start` takes the cap, so tests use 8.
- **Tests:**
  - `fdpass.rs`: `a_packet_sent_survives_its_senders_close`. A socketpair; `try_send_with_fds` with a pipe's write
    end; drop the sending socket and the local copy. The peer still receives the packet, and writing to the received
    fd reaches the pipe's read end. Plus `try_send_with_fds` into a peer that never reads returns `Ok(false)` within
    a bounded loop of sends.
  - `keeper/tests.rs`:
    - `a_register_with_nothing_queued_is_sent_before_it_returns`: `backlog() == 0` right after `register`, and the
      fake reads it with its 2 fds.
    - `queued_messages_keep_their_order_behind_a_backlog`: the fake does not read. `close` many terminals (bounded
      loop) until `backlog() > 0`, then `register(9)` and `close(9)`. The fake then reads everything: all `Close`s in
      order, `Register(9)` with fds, then `Close(9)`.
    - `a_keeper_that_stops_reading_is_lost_past_the_cap` (cap 8): `lost` fires once (`recv_timeout(LIVENESS)`), and
      later calls send nothing.
  - Breaks: the direct send skips the count check (ordering test fails); the cap check removed (lost never fires).
- [ ] Red, implement, breaks, `scripts/check.sh`. Commits:
      - `feat(jetty-platform): a descriptor send that never blocks` (`Refs #428`);
      - `fix(apps/server): the keeper link sends at once when nothing waits, and bounds its backlog`
        (`Refs #428 #431`).

## Task 9: A panic exit writes out the link's backlog (apps/server, #428)

- **Files:** `apps/server/src/keeper.rs` (`flush`, `FLUSH_WAIT`), `main.rs` (`TerminalsLeftToKeeper` arm),
  `keeper/tests.rs`.
- **Interfaces:** `pub(crate) fn flush(&self, wait: Duration) -> bool`: waits on the `Condvar` until the backlog is 0
  or `wait` passes; `true` at once with none; it does not mark the link ending. `run_server` calls
  `link.flush(FLUSH_WAIT)` on `Err(TerminalsLeftToKeeper)`, then returns as today. Fix the comment at
  `main.rs:371-374`.
- **Tests:**
  - `flush_waits_for_the_backlog_to_be_written`: build a backlog as in Task 8.
    - `flush(Duration::ZERO)` → `false`.
    - On a thread, `flush(LIVENESS)`; the fake reads everything; the flush returns `true`.
    - Adversarial: `flush` with no backlog → `true` without the fake reading.
  - Break: `flush` returns at once.
- [ ] Red, implement, break, `scripts/check.sh`. Commit `fix(apps/server): a panic exit writes out what the keeper
      link still holds` (`Refs #428`).

## Task 10: Close the plan

- [ ] Rebase: `git -c rerere.enabled=false rebase main`. Then
      `git log --oneline <old-base>..main -- crates/jetty-server crates/jetty-core apps/server crates/jetty-platform`.
      Re-read each change against this plan, especially `router/panics.rs` (context-host) and `router/restore.rs`.
      Rebuild, then `scripts/check.sh` with every count and the untouched check.
- [ ] Write "## Ledger of rulings" here: base sha, Task 0's counts and answers, each ruling. Commit
      `docs(plans): the crash survival plan's ledger of rulings`.
- [ ] Land: `scripts/land.sh`; it prints `land: LANDED <sha> on main`.
- [ ] Close each issue: `gh issue close N --comment "landed in <sha>: <one line>"`.
  - #427, #428: the decision table's line.
  - #438, #444, #576.
  - #431: comment instead, naming the two items landed and the eight left (K2).
- [ ] File one issue with the residuals: Review Focus 3, the upgrade-then-abort late orphan left running unseen, and
      Review Focus 4 if Task 0 found no restart limit.
- [ ] Retire this plan per `docs/rules/process/specs-and-plans.md`, walking it section by section. What shipped is
      already in the module docs and ADR-0034. Each residual goes to its issue. Commit the deletion, naming the sha
      that holds it.
- [ ] Remove the worktree and the `plan/crash-survival` branch. Report the ledger and the counts, with Review Focus 5
      marked NOT MEASURED.

## Ledger of rulings

Executed on `plan/crash-survival` from base 280bf174, rebased onto 3257c3b4 before landing.

**Task 0.** `git log aba7ddb1..main` over the plan's paths was empty, and every cited file:line matched (±1). rustix
1.1.6 has `SendFlags::DONTWAIT`. `live_settings.rs` sets nothing on the model. The keeper caps restarts at
`MAX_RESTARTS = 3` per `RESTART_WINDOW = 600 s` (`apps/keeper/src/table.rs`), so Review Focus 4 is bounded: a restore
that panics on every start gets three restarts, after which the keeper lets every program go. The gate at base:
Passed: 5948, Failed: 0. After the rebase: Passed: 6149, Failed: 0, 40 ignored; script suites Passed: 251, Failed: 0;
cargo deny ok; the untouched check prints nothing.

**Rulings** (deviation, reason, cost if wrong):
1. Task 1's keeper count command (`--lib keeper`) matched 0 tests, because the keeper module is in the `jetty-server`
   bin. Counted with `--bin jetty-server keeper::tests` instead (18 before, 18 after). Cost: none; the moved test
   names hash equal at base and head.
2. Task 1 added `pub(super)` only in `takeover/support.rs`: child test modules already see their parent's private
   fixtures. Cost: none.
3. The plan wrongly said `an_adopted_leaf_keeps_its_id_and_holds_nothing`'s leaf has no `held`. It had
   `held: Some("npm test")` and asserted `None`, which pinned #576's bug. The `held` line was dropped; the new tests
   pin `held` → `Some`. Cost: one fixture line.
4. Task 5's "both held" was read as "the router holds both terminals", not "a held command". Cost: one assertion.
5. Task 6's tests count `TermExited` on a cloned inbox as the drop signal, as well as kills. The scripted terminal's
   drop ends it without counting a kill, so the brief's "kills 2" read `[0, 0]` under the break. Cost: none; the
   reviewer confirmed the drop sends `TermExited`.
6. `after_escape` contains the whole `after_panic(None, ..)` call, not only `keeps()` and the leave, because it must
   never unwind and `end_after_panic` has uncontained steps. Cost: none; it is stricter.
7. The incoming-takeover escape test calls `Router::begin_incoming` directly. No harness existed, and no production
   hook was added. `run_takeover`'s wiring through the guard is not pinned: no seam panics on the router thread
   outside a turn.
8. A late orphan is closed only when a terminal this server holds has its id with another program, or when
   `recover_late` refuses it. An id this server issued whose terminal has already ended is taken over. Refusing every
   issued id would also refuse the ids a reserving restore keeps free. Cost: none found.
9. The link's ordering test passes deterministically under correct code. Whether it catches the "skip the count
   check" break depends on timing: it did in 30 of 30 runs. A deterministic catch would need a seam in the send
   path. Cost: the break could slip past a rare run.
10. The final review found that a late orphan still in the inbox when the loop ends `Clean` was dropped unclosed,
    which this branch introduced. It is fixed: the exit's drains close it in the keeper. Cost: a small change to the
    exit path, tested.
11. One fix-wave commit failed clippy on its own. Its follow-up was folded into it before landing, so every commit
    passes the gate. Cost: a local rewrite of this unlanded branch only.
12. The decision table's boundaries are the plan's, and the owner approved the plan when it landed (280bf174). The
    retirement treats them as ruled, not as open boundaries to bring back.

**Accepted without change** (each review triaged them as not blocking): overlapping test names in the adoption tests;
untested fallbacks (a recovery restore that itself panics; `recover_late` into an attached "Recovered"; the link's
failed-send wake-up of a waiting `flush`); a lost link reporting `whole: false` and so renumbering fresh shells for
nothing; `end_after_panic` running twice when one of its uncontained steps panics without a keeping keeper; the
direct-send test catching "always queue" only by timing; skipping the optional upgrade test for a held command, since
no upgrade test carries `held`. NOT MEASURED: Review Focus 5, a real `SIGKILL` end to end.

**Residuals** go to one issue, filed at landing: Review Focus 3, the id collision with the keeper's id-keyed table; a
late orphan left unseen when an upgrade then aborts; "Recovered" naming after a user-named one or a second crash;
Review Focus 4's three restarts; and sizing `QUEUE_CAP` against `RLIMIT_NOFILE`.
